# Contributing to syndicate-ctrl

For controller support, start with [Adding a controller module](docs/adding-a-controller.md) and the working [`simple-midi` implementation](src/devices/simple_midi.rs).

## Development

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
```

Use dry-run mode and virtual MIDI sources first. Do not send unverified protocol messages to physical hardware.
Document the manufacturer's MIDI specification, firmware assumptions, unsupported controls, and hardware tests performed.

## Controller contributions

- Keep MIDI protocol code in a device module.
- Use the shared runtime for connection recovery, status, and LED output.
- Use typed actions instead of embedding application OSC addresses in new mappings.
- Validate configuration and MIDI values.
- Do not replay old actions after recovery.
- Preserve existing controller behavior unless a change is explicitly documented and tested.
- Add tests for held-control cleanup, deck changes, duplicate messages, pickup, and two-unit identity where applicable.

A pull request should explain the mapping, required setup, test results, and remaining hardware validation.
Include screenshots or a control diagram when useful, but do not include private settings, logs, recordings, or device IDs from another person's system.

The repository license is in [LICENSE](LICENSE).
