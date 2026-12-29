# gio-sys, without GIO

`vendor/gio-sys` takes the place of the crate gio-sys 0.22.11, through the `[patch.crates-io]` part of `Cargo.toml`. It is not a copy, but two functions of our own.

GIO is a library that comes along with GStreamer. When Windows loads it, it begins to list all installed programs, in a thread of its own. That took about one second of processor time at each start of beam, and again in each locked-down
decoder. beam uses nothing of GIO, and neither do the parts of GStreamer that it loads.

Only the crate glib asks for it. Before it makes an object, it looks whether its type is one of two from GIO that have to be made in another way. Without GIO there can be no such type, so the two functions here answer with the number for
no type, and the object is made as always.

With a new version of glib, `Cargo.toml` in here has to get the version number that glib wants. If glib then uses more of GIO, it does not compile. Once glib can be had without its feature `gio` through the crate gstreamer, delete this
folder and its line in `Cargo.toml`.
