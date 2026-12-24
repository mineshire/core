# Mineshire core

This is the part of [Mineshire](https://mineshire.com) that touches your computer. It downloads server software and Java, starts and stops Minecraft servers, reads and writes their files, and makes backups. The desktop app uses it, and so does Reeve, the program that runs servers on a Raspberry Pi or a VPS.

The source is here so you can check what it does before you trust it with your worlds. You can read it, build it, and test it, but you can't share it or build your own product from it. See [Licence](#licence).

The app's interface, accounts, and online services aren't in this repository.

## How this repository works

We develop Mineshire in a private repository. After each app release, a bot copies the core of that release here as one commit, so every commit matches a version from the [changelog](https://mineshire.com/changelog).

Pull requests are off. If you find a bug, open an issue with the version and the steps that cause it. For a security problem, follow [SECURITY.md](SECURITY.md).

## Where to look

| Path | What it does |
|---|---|
| `src/provision`, `src/install.rs`, `src/upgrade.rs` | Installs and updates server software |
| `src/download` | Downloads files, checks their checksums, unpacks zips |
| `src/java.rs`, `src/java_system.rs` | Finds or downloads the right Java |
| `src/runtime` | Starts, stops, and watches server processes, and holds Reeve's sandbox |
| `src/files` | File access inside a server folder, and what a friend or an AI app can't change |
| `src/addons`, `src/modpack` | Plugins, mods, and modpacks from Modrinth, CurseForge, and Hangar |
| `src/backups.rs`, `src/worlds`, `src/cloud` | Backups, worlds, and cloud copies |
| `src/mcp` | The tools an AI app can use, and the permission each one needs |
| `src/api` | The commands Reeve accepts |

## Build and test

You need Rust 1.82 or newer.

```sh
cargo build
XDG_DATA_HOME="$(mktemp -d)" cargo test
```

The tests write to Mineshire's data folder. On Linux, `XDG_DATA_HOME` points them at an empty one, so your own servers stay out of it. Tests that download real server software are skipped unless you add `-- --ignored`.

CurseForge requests go through Mineshire's API. A debug build looks for that API on `127.0.0.1:1424`, so CurseForge doesn't work there.

## Licence

Copyright 2026 LogicByte Studios. The source is under the [PolyForm Strict License 1.0.0](LICENSE): you may use it as it is for noncommercial purposes, and you may not distribute it or make changes.

We add one permission: you may change your own copy to look for bugs and security problems, as long as you don't share the changed copy or a program built from it.

The Mineshire app has its own terms at [mineshire.com/legals](https://mineshire.com/legals). For anything else, write to legal@mineshire.com.
