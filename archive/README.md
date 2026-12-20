# The archive

Paja is being refocused on Leima and its skill library ([charter](../docs/design/leima.md)), and the factory's parts
are being set aside here. What is in `archive/` is kept as it was when it moved, not deleted: it is not built, checked,
released or maintained, and gets no fixes. Nothing at the repository's root depends on it, and the root workspace
excludes it. A change here waits for the person's approval (`.paja/boundary`).

## Paja Desk

`desk/` is Paja Desk, a desktop app (Tauri 2) over Paja's core for watching and steering a factory: its board, workers,
spend and the questions that wait for the person. It called the core in-process, as one more door beside the CLI and
the MCP server, and kept no state of its own.

The last release that shipped it is [v0.11.0](https://github.com/eppu-peltonen/paja/releases/tag/v0.11.0); its
installers stay downloadable there. An installed Desk keeps running the `paja` it was installed with.

What else of Desk's is kept:

- `docs/desk.md`: the parts of Paja's user docs that were about Desk, and the Desk rules `CLAUDE.md` held.
- `docs/design/desk.md`: its design system; `docs/design/architecture-desk.md`: its section of the architecture.
- `docs/images/`: its screenshots.
- `desk/structure-rules`: the structure rules that held its screen to the design system.
- `ci/desk.yml` and `ci/release-desk.yml`: the CI job that checked it and the release job that built its installers.
  Nothing runs them.

### Building it by hand

`archive/` is a workspace of its own (`Cargo.toml` here, with the package and lint settings Desk took from the root,
and `Cargo.lock`, the root's lock file on the day Desk moved). Desk's `paja` dependency is pinned by git tag to
v0.11.0, so later changes to the core can't break it; building fetches that tag from GitHub. From the repository's
root:

```sh
cargo build --manifest-path archive/Cargo.toml -p paja-desk
```

It needs Rust 1.89 or newer and a webview's development files: WebView2 on Windows (Windows 10 and 11 have it), and on
Linux WebKitGTK (on Debian or Ubuntu: `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev`). Its tests
(`cargo test --manifest-path archive/Cargo.toml -p paja-desk`) also want Node for the screen's tests, and two of them
read the root workspace's `paja`, so they hold only while the root's core is still at Desk's version. The installers
are built as `ci/release-desk.yml` shows, with `cargo tauri build`.

## Bringing a part back

A part wanted again is moved back out of `archive/` by a new issue of its own, which says why and what it needs to
build and pass the checks again. Nothing here is edited in place.
