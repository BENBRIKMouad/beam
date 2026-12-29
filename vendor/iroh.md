# iroh, with one small opening

`vendor/iroh` is iroh 1.7.0 from crates.io without its examples and tests, and with `iroh.patch` on top. `Cargo.toml` puts it in the place of the original.

The patch changes nothing in what iroh does. It adds `Connection::quic_path`, and the names `QuicPath` and `PathStatus` for it. With that, `src/detour.rs` can say that answers go through the relay
while the direct path works in one direction only. iroh keeps this to itself.

`cargo update` does not touch this copy. For a new version:

1. Download the crate, and put its `src`, `Cargo.toml`, `build.rs`, `README.md` and `LICENSE-BSD3` here.
2. Take the `[[example]]`, `[[test]]`, `[[bench]]` and `dev-dependencies` parts out of its `Cargo.toml`.
3. Run `git apply --ignore-whitespace --directory=vendor/iroh vendor/iroh.patch`.

Once iroh offers the same by itself, delete this folder and its line in the `[patch.crates-io]` part of `Cargo.toml`.
`check-libraries.ps1` looks for known security holes in this copy too.
