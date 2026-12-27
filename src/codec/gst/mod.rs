//! Encodes and decodes pictures with GStreamer. This file starts it, loads the few parts of it that we ship, and puts them in a row.
use anyhow::{Context, Result, anyhow, ensure};
use gstreamer as gst;
use gstreamer::glib;
use gstreamer::prelude::*;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows::core::w;

mod decoder;
mod encoder;
mod makers;
mod nvidia;
mod texture;

pub use decoder::Decoder;
pub use encoder::{Encoder, Frame};
use texture::Device;

/// Where the files of both engines are.
pub fn folder() -> Result<PathBuf> {
    let mut name = [0; 1024];
    let length = unsafe { GetModuleFileNameW(Some(GetModuleHandleW(w!("gstreamer-1.0-0.dll"))?), &mut name) } as usize;
    ensure!((1..name.len()).contains(&length), "GStreamer's folder has too long a name");
    let file = PathBuf::from(String::from_utf16(&name[..length])?);
    Ok(file.parent().context("GStreamer lies in no folder")?.into())
}

fn start() -> Result<()> {
    static STARTED: OnceLock<Result<(), String>> = OnceLock::new();
    let started = STARTED.get_or_init(|| {
        // Another GStreamer on this PC is none of our business. And without a list of parts on the disk, there is nothing
        // to look for and no second process to do it, which the locked-down decoder could not start.
        let only_ours = [
            ("GST_REGISTRY_DISABLE", "yes"),
            ("GST_REGISTRY_FORK", "no"),
            ("GST_REGISTRY_UPDATE", "no"),
            ("GST_PLUGIN_PATH_1_0", ""),
            ("GST_PLUGIN_SYSTEM_PATH_1_0", ""),
        ];
        // On Windows, this is safe at any time.
        only_ours.iter().for_each(|(key, value)| unsafe { std::env::set_var(key, value) });
        // Whatever goes wrong, we report in one line of our own.
        glib::log_set_default_handler(|_, _, _| ());
        gst::init().map_err(|e| e.to_string())
    });
    started.clone().map_err(|e| anyhow!("GStreamer does not start: {e}"))
}

/// Loads a part of GStreamer, once.
pub fn load(name: &'static str) -> Result<()> {
    static LOADED: Mutex<Vec<(&str, gst::Plugin)>> = Mutex::new(Vec::new());
    start()?;
    let mut loaded = LOADED.lock().unwrap();
    if !loaded.iter().any(|(old, _)| *old == name) {
        let file = folder()?.join(name).with_extension("dll");
        let plugin = gst::Plugin::load_file(&file).with_context(|| format!("cannot load {name}.dll, which belongs to beam"))?;
        loaded.push((name, plugin));
    }
    Ok(())
}

/// GStreamer has a kind of its own for each graphics card. This makes the one for the card of `device`.
/// None if there is none, because the card or its driver cannot do it.
pub fn made_for(device: &Device, start: &str, end: &str) -> Option<gst::Element> {
    let names = std::iter::once(format!("{start}{end}")).chain((1..8).map(|n| format!("{start}device{n}{end}")));
    names
        .filter_map(|name| gst::ElementFactory::make(&name).build().ok())
        .find(|element| element.property::<i64>("adapter-luid") == device.card)
}

pub fn element(name: &str) -> Result<gst::Element> {
    gst::ElementFactory::make(name).build().with_context(|| format!("GStreamer has no {name}"))
}

/// Some elements, one after the other. What we give to the first is worked on at once and in our own thread, so nothing
/// waits in between.
pub struct Chain {
    pipeline: gst::Pipeline,
    into: gst::Pad,
    out: gst::Pad,
    results: Receiver<gst::Buffer>,
}

impl Chain {
    /// `takes` and `gives` say what goes in and what has to come out.
    pub fn new(device: &Device, takes: &gst::Caps, elements: &[gst::Element], gives: &gst::Caps) -> Result<Self> {
        let into = gst::Pad::builder(gst::PadDirection::Src)
            // Those who know that this is live keep no pictures back.
            .query_function(|pad, parent, query| match query.view_mut() {
                gst::QueryViewMut::Latency(latency) => {
                    latency.set(true, gst::ClockTime::ZERO, gst::ClockTime::NONE);
                    true
                }
                _ => gst::Pad::query_default(pad, parent, query),
            })
            .build();
        let (sender, results) = channel();
        let template = gst::PadTemplate::new("out", gst::PadDirection::Sink, gst::PadPresence::Always, gives)?;
        let out = gst::Pad::builder_from_template(&template)
            .chain_function(move |_, _, buffer| {
                sender.send(buffer).map(|_| gst::FlowSuccess::Ok).map_err(|_| gst::FlowError::Eos)
            })
            .event_function(|_, _, _| true)
            .build();
        let pipeline = gst::Pipeline::new();
        pipeline.add_many(elements)?;
        gst::Element::link_many(elements)?;
        let chain = Self { pipeline, into, out, results };
        let (first, last) = (elements.first().context("no elements")?, elements.last().context("no elements")?);
        let entry = first.static_pad("sink").context("no way in")?;
        chain.into.link(&entry)?;
        last.static_pad("src").context("no way out")?.link(&chain.out)?;
        device.give(&chain.pipeline);
        chain.out.set_active(true)?;
        chain.into.set_active(true)?;
        chain.pipeline.set_state(gst::State::Playing).map_err(|_| chain.why())?;
        let segment = gst::FormattedSegment::<gst::ClockTime>::new();
        for event in [gst::event::StreamStart::new("beam"), gst::event::Caps::new(takes), gst::event::Segment::new(&segment)] {
            ensure!(chain.into.push_event(event), chain.why());
        }
        // It only keeps what it can work with. Pushing alone says nothing about that.
        ensure!(entry.current_caps().is_some(), chain.why());
        Ok(chain)
    }

    pub fn push(&self, buffer: gst::Buffer) -> Result<()> {
        self.into.push(buffer).map(|_| ()).map_err(|_| self.why())
    }

    /// The next result, if there is one within this time.
    pub fn take(&self, patience: Duration) -> Option<gst::Buffer> {
        self.results.recv_timeout(patience).ok()
    }

    /// The size of the pictures that come out.
    pub fn size(&self) -> Option<(u32, u32)> {
        let caps = self.out.current_caps()?;
        let caps = caps.structure(0)?;
        Some((caps.get::<i32>("width").ok()? as u32, caps.get::<i32>("height").ok()? as u32))
    }

    /// What went wrong, in GStreamer's words.
    pub fn why(&self) -> anyhow::Error {
        let error = self.pipeline.bus().and_then(|bus| bus.pop_filtered(&[gst::MessageType::Error]));
        match error.as_ref().map(|message| message.view()) {
            Some(gst::MessageView::Error(e)) => {
                let more = e.debug().and_then(|d| d.lines().last().map(|line| format!(" ({line})"))).unwrap_or_default();
                anyhow!("{}{more}", e.error())
            }
            _ => anyhow!("GStreamer gave no reason"),
        }
    }
}

impl Drop for Chain {
    fn drop(&mut self) {
        _ = self.pipeline.set_state(gst::State::Null);
        _ = self.into.set_active(false);
        _ = self.out.set_active(false);
    }
}
