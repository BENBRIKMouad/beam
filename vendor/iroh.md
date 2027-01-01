# iroh, with three small changes

`vendor/iroh` is iroh 1.7.0 from crates.io without its examples and tests, and with `iroh.patch` on top. `Cargo.toml` puts it in the place of the original.

The patch does three things:

- `Builder::require_hybrid_key_exchange` lets beam require [X25519MLKEM768](https://www.rfc-editor.org/rfc/rfc10024.html) for both sides of a peer connection.
  iroh already prefers it. Its usual `crypto_provider` setting would also force the same choice on HTTPS connections to relays and address lookup services.
- It adds `Connection::quic_path`, and the names `QuicPath` and `PathStatus` for it. With that, `src/detour.rs` can say that answers go through the relay while the direct path works in one direction
  only. iroh keeps this to itself.
- A new endpoint uses its first relay sooner. iroh asks all relays, and waits up to three seconds until three of them have answered. Before that it has no relay, so nobody can find it. Where two of the
  four never answer, that took the three seconds each time. Now it takes the nearest one 250 ms after the first answer. iroh asks as many servers as before, its report still ends as before, and
  may then choose another relay. The test for it, in `src/net_report.rs`, needs iroh's own `dev-dependencies`, so it only runs with the whole crate.
  iroh's own test `endpoint_relay_map_change` fails with this. It swaps the relays while the first report still runs, and does not expect a moment without one. beam never swaps the relays of an endpoint.

`cargo update` does not touch this copy. For a new version:

1. Download the crate, and put its `src`, `Cargo.toml`, `build.rs`, `README.md` and `LICENSE-BSD3` here.
2. Take the `[[example]]`, `[[test]]`, `[[bench]]` and `dev-dependencies` parts out of its `Cargo.toml`.
3. Run `git apply --ignore-whitespace --directory=vendor/iroh vendor/iroh.patch`.

Once iroh offers all three by itself, delete this folder and its line in the `[patch.crates-io]` part of `Cargo.toml`.
`check-libraries.ps1` looks for known security holes in this copy too.
