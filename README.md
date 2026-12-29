# Lockbox

**A free, open-source website and app blocker for macOS, Windows, and Linux.**

Most of us can't just step away from our computers—work, communication, and everyday life all happen on the same screens as our biggest distractions. When built-in limits are easy to dismiss and willpower runs thin, simple, enforceable boundaries make all the difference.

**Lockbox** helps you set clear guardrails for distracting websites and desktop apps, with optional password protection so your rules stick.

---

## Features

- **System-wide website blocking:** Blocks websites across Chrome, Safari, Firefox, Edge, Arc, and every other browser via your OS hosts file (IPv4 + IPv6, automatically covering both `domain.com` and `www.domain.com`) and flushes DNS.
- **One-time admin approval (macOS):** Lockbox installs a small privileged helper daemon the first time it changes your hosts file, so applying changes, break windows, and automatic restores happen silently—no admin password on every change. (Windows and Linux still show a privilege prompt per change.)
- **Cross-platform app blocking:** Add distracting desktop apps (like Telegram, Discord, or Slack) to the **Apps** tab and Lockbox's lightweight background watcher automatically closes them—no admin prompt needed.
- **Force Google SafeSearch:** One toggle locks Google SafeSearch on across all browsers and Incognito windows (via Google's official SafeSearch VIP) and requires your password to turn off.
- **Password-protected settings:** Lock your settings behind a password so you can't pause blocking or remove items on impulse (or hand the password to someone you trust).
- **Add while locked:** Even when settings are locked, you can still add and apply new websites or apps without unlocking—so you can tighten your guardrails anytime without weakening existing ones.
- **Daily break windows:** Set a quota (e.g. 2 breaks × 10 minutes per day) and start one on demand. Blocking lifts for the window, SafeSearch stays on, and blocking restores automatically when the timer ends. Each window is consumed on start, and your quota survives app restarts. Works with or without password protection—though pairing it with a password keeps the quota itself out of reach.
- **Batch changes:** Add or remove as many sites and apps as you want, then click **Apply Changes** once.
- **Lightweight, private, and free:** Built with [Tauri](https://tauri.app/) (Rust + React). No accounts, no tracking, no subscriptions.
- **Opt-in auto-updates:** Disabled by default. Enable automatic update checks (or click **Check Now**) to install signed updates from GitHub Releases.

---

## Download & Install

Grab the latest installer for **macOS**, **Windows**, or **Linux** from the [Releases](https://github.com/skend/Lockbox/releases/latest) page.

### macOS note (Gatekeeper)
Because Lockbox is a free open-source project and not notarized with a paid Apple Developer certificate, macOS may show *"Lockbox.app is damaged and can't be opened"* after downloading from a browser. After dragging the app to `/Applications`, clear the quarantine flag once in Terminal:

```bash
xattr -cr /Applications/Lockbox.app
```

Then open **Lockbox** normally.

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
   git tag v0.2.1
   git push origin main v0.2.1
   ```
4. GitHub Actions builds and publishes macOS (Apple Silicon & Intel), Windows, and Linux installers plus `latest.json`.

---

## License

[MIT](LICENSE)
