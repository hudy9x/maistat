<img src="docs/img/icon.png" width="96" alt="">

# maistat

CPU and RAM in your Mac's menu bar. Click it to see which open app is using them.

<img src="assets/screenshot.png" width="350" alt="The maistat panel: CPU history, RAM used and left, and open apps with their CPU and RAM">

- CPU for the last 60 seconds, and RAM used and left
- Open apps sorted by RAM or CPU, helper processes included
- Click an app to bring it to the front, or use the arrow keys and Return
- About 0.2% of one core and 22 MB of RAM with the panel closed (measured on an M1 Max)

## Install

[Download maistat.zip](https://github.com/hudy9x/maistat/releases/latest/download/maistat.zip) (Apple silicon), unzip it and move `maistat.app` to Applications.

The app isn't notarized by Apple, so macOS blocks the first launch. Open it once, then go to System Settings → Privacy & Security and choose **Open Anyway**. To start it at login, add it under System Settings → General → Login Items.

### Or build it yourself

Needs [Rust](https://rustup.rs). This installs to `~/Applications` and starts at login:

```bash
git clone https://github.com/hudy9x/maistat && ./maistat/install.sh
```

`./install.sh uninstall` removes it.

---

Made by [hudy9x](https://hudy9x.com).
