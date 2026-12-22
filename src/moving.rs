//! A stand-in for a game: fast motion over the whole primary monitor, with adjustable GPU work.
//! Runs as its own process, so it competes for the GPU the way a real game does.
use crate::gpu::{Gpu, Pass, texture_desc};
use anyhow::Result;
use std::io::Read;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::Shell::{ITaskbarList2, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, s, w};

/// The running picture. Closes when dropped.
pub struct Moving(Child, Option<ChildStdin>);

impl Moving {
    /// Starts the picture and waits until it is on screen.
    pub fn start(work_ms: f32) -> Result<Self> {
        let mut child = Command::new(std::env::current_exe()?)
            .args(["moving-picture", &work_ms.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take();
        let mut out = child.stdout.take().unwrap();
        let moving = Self(child, stdin);
        anyhow::ensure!(out.read(&mut [0; 1])? == 1, "the moving picture did not start");
        std::thread::sleep(Duration::from_millis(500));
        Ok(moving)
    }
}

impl Moving {
    pub fn running(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for Moving {
    fn drop(&mut self) {
        // Closing its input asks it to leave. Killing it mid-frame can freeze the next full-screen
        // program's first frames, so that is only the last resort.
        self.1 = None;
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        _ = self.0.kill();
        _ = self.0.wait();
    }
}

/// Body of the child process. `work_ms` is GPU time per frame. At 0 it only keeps up with the
/// monitor; above that it also draws as fast as it can, like a game with the frame limit off.
pub fn run(work_ms: f32) -> Result<()> {
    static STOP: AtomicBool = AtomicBool::new(false);
    // Never outlive the bench, even if it is killed.
    std::thread::spawn(|| {
        _ = std::io::stdin().read(&mut [0; 1]);
        STOP.store(true, Relaxed);
        // In case the picture itself is stuck.
        std::thread::sleep(Duration::from_secs(1));
        std::process::exit(1);
    });
    let gpu = Gpu::new()?;
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        // A click gives it the keyboard.
        if msg == WM_CLOSE || msg == WM_KEYDOWN && wparam.0 == VK_ESCAPE.0 as usize {
            STOP.store(true, Relaxed);
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
    let (w, h, hwnd, swap) = unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("beam-moving"),
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            w!("beam-moving"),
            w!("beam moving picture"),
            WS_POPUP,
            0,
            0,
            w,
            h,
            None,
            None,
            Some(instance),
            None,
        )?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 3,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };
        let factory: IDXGIFactory2 = gpu.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
        let swap: IDXGISwapChain3 = factory.CreateSwapChainForHwnd(&gpu.device, hwnd, &desc, None, None)?.cast()?;
        (w as u32, h as u32, hwnd, swap)
    };
    let pattern = Pass::new(&gpu, s!("ps_synth"))?;
    let work = Pass::new(&gpu, s!("ps_work"))?;
    let area = [0.0, 0.0, w as f32, h as f32];
    let scratch = gpu.texture(&texture_desc(w, h, DXGI_FORMAT_R8G8B8A8_UNORM, D3D11_BIND_RENDER_TARGET))?;
    let scratch = gpu.target(&scratch, DXGI_FORMAT_R8G8B8A8_UNORM)?;

    // Find how many draws take `work_ms`, once the GPU has reached full speed.
    let mut draws = 0;
    if work_ms > 0.0 {
        let mut query = None;
        unsafe { gpu.device.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut query))? };
        let query = query.unwrap();
        let began = Instant::now();
        let mut each = 0.0;
        while began.elapsed().as_secs_f32() < 1.0 {
            let batch = Instant::now();
            for n in 0..50 {
                work.draw(&gpu, &[None], [n, 0, 0, 0], &scratch, area);
            }
            unsafe {
                gpu.ctx.End(&query);
                let mut done = BOOL(0);
                while gpu.ctx.GetData(&query, Some(&mut done as *mut _ as *mut _), 4, 0).is_err() || !done.as_bool() {}
            }
            each = batch.elapsed().as_secs_f32() * 1000.0 / 50.0;
        }
        draws = (work_ms / each).round().max(1.0) as u32;
    }

    unsafe {
        _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        // Moves the taskbar out of the way, as it does for a game, without taking the keyboard.
        _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let taskbar: ITaskbarList2 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
        taskbar.HrInit()?;
        taskbar.MarkFullscreenWindow(hwnd, true)?;
    }
    let mut number = 0u32;
    while !STOP.load(Relaxed) {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        for n in 0..draws {
            work.draw(&gpu, &[None], [n, number, 0, 0], &scratch, area);
        }
        let target = gpu.target(&unsafe { swap.GetBuffer(0)? }, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        pattern.draw(&gpu, &[None], [w, h, number, 0], &target, area);
        unsafe { swap.Present(if draws == 0 { 1 } else { 0 }, DXGI_PRESENT(0)).ok()? };
        number += 1;
        if number == 1 {
            println!("ready");
        }
    }
    unsafe {
        drop(swap);
        DestroyWindow(hwnd)?;
    }
    std::process::exit(0)
}
