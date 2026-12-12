# SiteBlocker

**Take back control of your screen — without paying for a subscription or checking into a $10,000 tech rehab.**

We can't quit the internet cold turkey. Work, communication, and daily life all happen on the same glowing screens that quietly pull us into hours of digital escapism on YouTube, Reddit, social feeds, and endless rabbit holes. When willpower fades and every built-in browser blocker has an easy *"Ignore Limit"* escape hatch, good intentions turn into relapse.

**SiteBlocker** is a free, open-source, cross-platform desktop app (macOS, Windows, Linux) that lets you enforce your own **technology reintegration plan**—simple, hard-to-bypass guardrails that work across **every browser** on your machine.

---

## Why SiteBlocker?

- **Works across every browser — no loopholes.** Switching from Safari to Chrome, Firefox, Edge, or Arc won't get around your blocklist. SiteBlocker operates at the OS hosts level (IPv4 + IPv6, automatically covering both `domain.com` and `www.domain.com`) and flushes your DNS cache.
- **Blocks desktop apps too.** Some apps (like Telegram or Discord) bypass DNS altogether. Add any app name to the **Apps** tab and SiteBlocker's lightweight background watcher automatically closes it across macOS, Windows, and Linux—no admin prompt needed.
- **Built to prevent relapse.** Enable **Password Protection** to lock your settings so you can't pause blocking or remove sites in a moment of weakness—hand the password to a friend, partner, or accountability buddy.
- **Lock-friendly additions.** Even while settings are locked, you can still **add and apply** new distracting sites the moment you notice a new compulsion—without ever being able to weaken your existing rules.
- **Batch changes, one prompt.** Add or remove as many sites as you want, then click **Apply Changes** once to update your system hosts file.
- **Lightweight, private, and free forever.** Built with [Tauri](https://tauri.app/) (Rust + React)—no accounts, no telemetry, no subscriptions, no $10,000 detox required.
- **Opt-in auto-updates.** Disabled by default. Turn on automatic update checks (or click **Check Now**) to download and install signed updates straight from GitHub Releases.

---

## Download & Install

Grab the latest installer for **macOS**, **Windows**, or **Linux** from the [Releases](https://github.com/skend/SiteBlocker/releases/latest) page.

### macOS note (Gatekeeper)
Because SiteBlocker is a free open-source project and not notarized with a paid Apple Developer certificate, macOS may show *"SiteBlocker.app is damaged and can't be opened"* after downloading from a browser. After dragging the app to `/Applications`, clear the browser quarantine flag once in Terminal:

```bash
xattr -cr /Applications/SiteBlocker.app
```

Then open **SiteBlocker** normally.

### Chrome note (Secure DNS)
If Chrome has **Use secure DNS** set to a custom DNS-over-HTTPS provider, it may bypass the system hosts file. To make sure Chrome respects your blocklist, set **Chrome → Settings → Privacy and security → Security → Use secure DNS** to **Off** (or your current service provider).

---

## Development

### Prerequisites
- [Node.js](https://nodejs.org/) (v20+)
- [Rust](https://rustup.rs/) (`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`)
- Platform-specific [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) (on macOS, Xcode Command Line Tools are sufficient)

### Run locally
```bash
npm install
npm run tauri dev
```

### Build a release binary
```bash
npm run tauri build
```
Built installers/bundles are output to `src-tauri/target/release/bundle/`.

### Run Rust tests
```bash
cd src-tauri
cargo test
```

---

## Publishing a Release (Maintainers)

1. Add the private updater signing key as a GitHub Actions secret named `TAURI_SIGNING_PRIVATE_KEY` (and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` if encrypted).
2. Bump the version in `package.json`, `package-lock.json`, `src-tauri/tauri.conf.json`, and `src-tauri/Cargo.toml`.
3. Push a version tag:
   ```bash
   git tag v0.1.1
   git push origin main v0.1.1
   ```
4. Once the **Release** workflow finishes building macOS (Apple Silicon & Intel), Windows, and Linux installers plus `latest.json`, publish the draft release on GitHub.

---

## License

[MIT](LICENSE)
