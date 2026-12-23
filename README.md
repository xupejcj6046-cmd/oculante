阿梓系列：[阿梓相簿](https://github.com/xupejcj6046-cmd/azu-gallery)・[阿梓音樂](https://github.com/xupejcj6046-cmd/azu-music)・阿梓喵圖・[梓喵圖床](https://azu-cat.com/)・[全部作品](https://azu-cat.com/apps)

# 阿梓喵圖 AzuMeow

**阿梓喵圖是從 Oculante 改來的**（MIT 授權，原作者 © Johann Woelper，授權全文見 [LICENSE](LICENSE)）。zhtw.7 叫「阿梓看圖」，更早叫「Oculante 繁體中文改良版（表情改）」。

這是 [woelper/oculante](https://github.com/woelper/oculante) 的非官方分支，以官方 1.0.0-rc.4（`oculante-next` b4ba8c1）為底，加上繁體中文介面和幾項好用的改良。跟原作者沒有關係，問題請回報在這個倉庫，不要找原作者。

**下載**：到本倉庫的 [Releases](../../releases) 下載 `AzuMeow.exe`（Windows 64 位元，免安裝，直接執行；zhtw.7 叫 `AzuViewer.exe`，zhtw.6 以前叫 `oculante.exe`）。設定檔還是放在原本的 `oculante` 資料夾，舊版設定照用。

## 改了什麼

- **繁體中文介面**（台灣用語）：工具列、選單、編輯面板、濾鏡名稱、設定、開檔視窗、提問視窗都改成中文；優先用微軟正黑體。官方沒有語系機制，所以中文是直接寫進程式，沒有切換回英文的選項。
- **開圖和換圖更快**：先在背景讀好前後幾張，大張的 JPEG、WebP 解碼也加快了，畫質和原始尺寸不變。
- **簡單編輯面板**（照手機相簿分成四頁）：
  - 調整：亮度、對比、飽和度、色溫、銳利度、暗角、一鍵自動調整。
  - 濾鏡：鮮豔、柔和、黑白、復古、冷色、暖色、底片、高對比，按鈕上看得到套好的樣子，套上後滑桿還能微調。
  - 畫圖：直線、箭頭、方框、圓框（可選空心／實心）、文字、用塗的馬賽克（官方標註工具，已中文化）。
  - 變形：拉框裁切（自由／1:1／4:3／16:9／原比例）、向左／右轉、翻轉、拉直（任意角度，自動裁掉黑角）、梯形校正（拉四個角）、縮放百分比。
- **保留原圖**：任何存檔要蓋掉已經有的檔案前（存檔、另存新檔選到原檔、進階面板存檔），先把原圖留一份在 `%APPDATA%\oculante\原圖\`，之後可以「復原成原圖」；設定頁看得到占多少空間、可以一鍵清掉。
- **存檔並複製**：存好直接放進剪貼簿，可以貼到 LINE、Discord。
- **JPEG 無損存檔**：只有轉向、翻轉、裁切時，存檔不重新壓縮，畫質不變（裁切邊緣最多少 15 像素，對齊 JPEG 的格子）。
- **存檔更安全**：先寫暫存檔再換掉原檔，寫壞不會毀掉原圖；保留 EXIF（拍攝日期等）和檔案修改時間，相簿排序不會亂。
- **另存新檔**：從這張圖所在的資料夾開始，預設檔名「原檔名_編輯」，已有同名就自動編號（_編輯2），不會蓋掉上次存的。
- **看圖用滿視窗**（zhtw.5）：控制列移到下方，滑鼠停在圖上約 1 秒就淡出，滑鼠移出視窗或圖片區馬上淡出，移動滑鼠再出現，停在控制列上不會消失；顏色改得低調，不搶照片的顏色。圖片位置和畫質跟 zhtw.4 一樣。
- **工具列整理**：常用按鈕加上文字，其他收進「更多」；「關閉圖片」和「結束程式」分開；新增排序按鈕；刪除會進資源回收筒。
- **設定整理**：只留常用的看圖、外觀、原圖備份和圖片關聯。
- **Windows 圖片關聯**：「更多 → 偏好設定 → Windows 圖片關聯」可以把 16 種圖片格式登記到「開啟檔案方式」，再由你在 Windows 選預設程式；「重設關聯」只移除這裡新增的登記。圖片檔用 Windows 一般的圖片圖示（zhtw.8 起），用舊版登記過的，換新版後可以直接重新登記或重設。
- **圖打不開時講清楚**：畫面會寫「這張圖打不開」，不會停在上一張；已經刪掉的檔案會從「最近開啟」移除。
- **視窗**：開程式時視窗先出現，開在滑鼠所在螢幕的正中間（zhtw.6）；開程式或換螢幕時，視窗不會跑出螢幕外；設定裡可選「開啟時最大化」；全螢幕按 Esc 就能離開。
- **動圖重播、重複**（zhtw.6）：開動圖時控制列多「重播」和「重複」兩個按鈕（Shift+Home 重播、Shift+L 切換重複）；沒切過就照檔案本身的播放次數。
- **有新版提示**（zhtw.6）：開程式後在背景查這個倉庫的 Releases（每天最多一次、最多等 5 秒，不拖慢開圖），有新版時「更多」右上角出現小點，選單第一項「有新版 x.y.z」點了開下載頁。只提示，不會自動下載或安裝；「偏好設定 → 新版」可以關掉，也可以按「現在檢查」。
- **改名阿梓看圖**（zhtw.7）：視窗標題、偏好設定、Windows「開啟檔案」清單都顯示「阿梓看圖」，下載檔改叫 `AzuViewer.exe`。設定檔資料夾、查新版連的倉庫都沒改。
- **再改名阿梓喵圖**（zhtw.8）：視窗標題、偏好設定、Windows「開啟檔案」清單改顯示「阿梓喵圖」，下載檔改叫 `AzuMeow.exe`。設定檔資料夾、查新版連的倉庫一樣沒改，舊版照樣查得到新版。
- **小圖示看得出眼睛、查新版不怕次數限制**（zhtw.9）：工作列、標題列、檔案總管用的小圖示改成只裁眼睛那一塊，32、48 像素看得出兩隻眼睛，16 像素只看得出一隻眼睛的輪廓。查新版改讀這個倉庫 `releases/latest` 的跳轉，不再受 GitHub API 沒登入每小時 60 次的限制。

**隱私**：除了上面的查新版，這個版本不會自己連網。查新版只連 GitHub：先讀這個倉庫 `releases/latest` 跳轉到哪一版（只讀回應標頭，不載網頁），讀不懂才改問 `api.github.com` 的 Release 清單；不送出任何圖片、檔名或設定，GitHub 會看到一般連線都有的 IP 位址。

每項修改的原因和放棄的做法寫在 [決策紀錄.md](決策紀錄.md)。

## 拿掉了什麼

為了讓程式小一點、介面簡單一點，zhtw.4 拿掉官方的完整編輯面板，包括曲線、色階、直方圖、測量、色版切換、調色盤和圖片比較。需要這些功能請用 [zhtw.3](../../releases/tag/v1.0.0-rc.4-zhtw.3) 或官方版。

## 測試狀況

- `cargo test`：376 項通過、0 項失敗、1 項略過（Windows 上測）。
- 壓力測試約 32 分鐘：3,000 張圖換了將近 1.2 萬次，沒有當機或卡死，記憶體沒有一直漲。看很多大圖時會用到電腦記憶體的 1/16 當快取，跟舊版一樣。
- 雙螢幕、高 DPI 螢幕還沒測。
- 圖片關聯的登記和重設只在隔離的測試登錄跑過，還沒在實際使用的帳戶上按過。
- 經過多輪程式審查（Claude Code、OpenAI Codex），找到的主要問題都已修正，先不修的寫在決策紀錄。
- 只在 Windows 上編譯和使用過；macOS、Linux 沒測。目前仍是測試版，請先備份重要圖片。

## 授權

跟原版一樣是 MIT 授權（見 [LICENSE](LICENSE)），原作者著作權 © Johann Woelper。

---

以下是原版說明（英文）：

<h1 align="center">
    <img alt="banner" src="res/banner.avif">
</h1>

 _A no-nonsense hardware-accelerated image viewer_

[<img src="res/download.svg" height="50">](https://github.com/woelper/oculante/releases/latest)

Oculante's vision is to be a fast, unobtrusive, portable image viewer with a wide range of supported image formats while also offering image analysis and basic editing tools.

Oculante is a free, open-source, bloat-free, and privacy-respecting image viewer that is fast to start up and open images. It is available on Windows, Mac, Linux, FreeBSD, and NetBSD, and supports a wide range of image formats. Oculante caches images for faster reloading and can correctly display unassociated channels. It also includes features for basic image analysis, and offers SIMD-accelerated, basic nondestructive editing tools such as cropping, resizing, painting, rotating, blurring, and more!

[![](https://dcbadge.limes.pink/api/server/https://discord.gg/2Q6cF5ZWe7)](https://discord.gg/https://discord.gg/2Q6cF5ZWe7)
---
[![CI](https://github.com/woelper/oculante/actions/workflows/ci.yml/badge.svg)](https://github.com/woelper/oculante/actions/workflows/ci.yml)
---
![GitHub all releases](https://img.shields.io/github/downloads/woelper/oculante/total?label=release%20downloads)
![Crates.io](https://img.shields.io/crates/d/oculante?label=crates.io%20downloads)
![Screenshot](res/previews/front.png "Screenshot")

## Flipbook

With configurable caching, Oculante can quickly step through image sequences:

![Screenshot](res/previews/flipbook.avif "Screenshot")

## Inspection

Get information about pixel values and position, with precise picking:

![Screenshot](res/picker.gif "Screenshot")

## File Management

Oculante's built-in File Manager allows you to access files on your system without leaving the application. This makes it easy to compare images, especially with the dedicated compare option that lets you flip between images while preserving the zoom level and position.

![Screenshot](res/previews/file_manager.png "Screenshot")

## Correct color channel display:

Images may contain color information that is masked by the alpha channel. Although it is present you will not see it since usually RGB values are multiplied with the A channel when displayed. Oculante allows you to inspect all channels individually and see color data without transparency applied.

![Screenshot](res/premult.png "Screenshot")

## Installation

Find and download the correct executable for your operating system on the [releases](https://github.com/woelper/oculante/releases/latest) page. The download is small, around 25MB, as we link dependencies statically by default. We also have packages available for ARM Linux. Have a different OS? Please feel free to open an issue if you want your operating system of choice supported!

For those looking to manage Oculante through a package manager, please see the options below.

### Cargo

```sh
cargo install oculante
```

### Linux

- Arch Linux 

```sh
pacman -S oculante
```

```sh
paru -S oculante-git
```

- NixOS

```sh
environment.systemPackages = [
    pkgs.oculante
];
```

- openSUSE

```sh
zypper install oculante
```

- Flatpak

```sh
flatpak install flathub io.github.woelper.Oculante
```

### BSD

- FreeBSD

```sh
pkg install oculante
```

- NetBSD

```sh
pkgin install oculante
```

### Windows

- Installer: `oculante_setup.exe` on the [releases](https://github.com/woelper/oculante/releases/latest) page. It installs Oculante for you alone, without admin rights (or for everyone, if you choose), adds it to "Open with" for every format it reads and to the default apps of Windows, and removes all of it again when uninstalled. `oculante.exe` next to it runs without installing.

- Scoop

```sh
scoop install extras/oculante
```

## Build Dependencies

Rust 1.98 or newer, nasm, cmake and a C compiler. No system libraries are needed.

Linux (Debian):

`sudo apt-get install build-essential nasm cmake`

Windows:
Install Nasm from https://www.nasm.us and CMake from https://cmake.org

Mac:
`brew install nasm cmake`

## Updates

Oculante only gets updated when it improves something for you. You'll still see new releases about every month or two! To stay up to date, download the new release from the releases page. Updates are also managed through your package manager if you installed through one.

## Uninstalling

To uninstall Oculante, simply delete the executable file and the data folder (installed with `oculante_setup.exe` on Windows: uninstall it in the settings of Windows, then delete the data folder). You can find the data folder in the relevant location for your operating system below.

- Windows: `~/AppData/Local/.oculante`
- Mac: `~/Library/Application Support/oculante`
- Linux & BSD: `~/.local/share/oculante`

## Roadmap

You can see what we're currently working on in our [Release Plan](https://github.com/users/woelper/projects/2/views/1), or our [Milestones](https://github.com/woelper/oculante/milestones)!

## Features

- Image info: pixel position, color info, color histogram.
- Files with several images: the pages of a TIFF, the images of a HEIC, the frames of a DICOM file and the layers and cube faces of a KTX2 texture are listed in the info panel and shown one at a time, Up and Down go through them.
- Non-destructive editing, painting, and operator stack.
- Lossless JPEG editing: Crop, rotate, mirror without recompressing data.
- Built-in File Manager: Bookmark directories, favorite and manage files.
- Image tools: Image comparison, Measuring tools, Color pallete generation.
- User Interface: Dark/Light/System Themes, Zen Mode, Always on Top, Position/Scrub Bar, Fit image to view.
- Metadata and Metafile support: Load EXIF data and save metafile edit stacks.
- Focused on Performance: Threaded image loading, configurable image caching, Low cpu usage, pretty fast startup / loading time.
- Color Channel support: Display individual RGBA channels, unassociated / unpremultiplied alpha.
- Color management: images with a color profile, like photos from phones in Display P3, are shown in sRGB with the right colors. Can be turned off in the settings.
- Network listen mode: Start with `oculante -l port` and oculante will switch to receive mode, listening on that port.
- Load files from stdin: pipe your data with `cat image | oculante -s`.

### Image format support

- bmp
- gif (animation support and correct timing)
- hdr, tonemapped
- ico
- icns (via `rust-icns`)
- jpeg
- jpeg2000 (via `jpeg2k`, feature "j2k", on by default)
- png
- pnm
- tga
- jxl (JPEG XL, via `jxl-oxide`)
- avif
- tiff (via `tiff` with additional float/half support)
- webp
- farbfeld
- DDS (DXT1-5, via `dds-rs`)
- KTX2: Basis Universal and ASTC (via `basisu`), BC1-7, ETC2 and EAC (via `texture2ddecoder`), 8 and 16 bit, half and float formats
- DICOM (via dicom-rs) - Some metadata supported, too.
- psd (via `psd`)
- svg (via `resvg`)
- exr (via `exr-rs`), tonemapped
- RAW (via `rawler` from dnglab, `quickraw` for the rest - cr2, cr3, crw, nef, nrw, arw, srf, sr2, raf, rw2, orf, pef, dng, srw, 3fr, fff, iiq, mos, mef, mrw, kdc, erf, x3f, ari, arq, braw, r3d, ori, rwl, raw). The preview the camera made is shown, files without a big one are developed. Since raw is a complex field without true standards, not all camera models are supported.
- ppm
- HEIC/HEIF (via `heic-rs`, in pure Rust), with every image a file holds, camera HIF (4:2:2) included
- qoi
- kra (Krita files)
- ora
- otb
- pcx
- sgi
- wbmp
- xbm
- xpm

### Misc examples:

Viewing EXIF data

![Screenshot](res/screenshot_exif.png "Screenshot")

Extracting a signature

![signature example](res/ex-signature.gif "Extracting a signature")

## Credits

Photos used in tests and screenshots:

https://unsplash.com/@mohsen_karimi

https://unsplash.com/@frstvisuals

https://unsplash.com/@eberhardgross

UI Design:

[Stoppedpuma](https://github.com/Stoppedpuma)

## Privacy pledge

Oculante does in no way collect or send anonymous or non-anonynmous user data or statistics. Oculante is and will remain free and open-source. There will never be ads.
Apart from the update check of this fork (see the note below), there is only one instance where oculante interacts with the network, and it never happens without being triggered by the user:
- Listening for incoming images on a custom port (must be set on command line)

（繁中改良版另外會在開啟時查新版：每天最多一次連 GitHub 問這個倉庫的最新版，可在偏好設定關掉，見上方「隱私」。This fork also checks GitHub for a newer release of this fork at most once a day; it can be turned off in the settings.）

Links in the app, like the one to the project page, open in your browser when you click them.

In addition, Oculante saves some settings locally, for example:
- UI accent color
- Keybindings
- Vsync preferences
- Whether the directory index bar is displayed
- Recent files

## Code signing policy

The Windows downloads, `oculante.exe` and `oculante_setup.exe`, are signed. Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

- Committers and reviewers: [woelper](https://github.com/woelper), [Stoppedpuma](https://github.com/Stoppedpuma), [0323pin](https://github.com/0323pin)
- Approvers: [woelper](https://github.com/woelper), [Stoppedpuma](https://github.com/Stoppedpuma)

Only what the release workflow of this repository builds from its source gets signed, and every release is approved by hand before it is signed. Everyone with access to the repository or to SignPath uses multi-factor authentication.

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it, see the privacy pledge above.

## License

This project is MIT licensed, but some parts such as the LUTs in res/LUT are under the GPL license. As a result, we're making our entire source code public. If you would like to use Oculante without publishing your source code, please remove any GPL-licensed components and their references.

### Extras
<details>
<summary>Cargo Features</summary>

- `turbo` (on by default), the turbojpeg library will not be used to open jpeg images. You won't need Nasm to be installed.

- `file_open` will enable/disable a OS-native file open dialog. This pulls in additional dependencies and is enabled by default. Disabling it will enable a custom file dialog. This will probably the default in the future.

- `heif_native` (on by default) HEIC and HEIF in pure Rust. `heif` is a second name for it, it used libheif before 1.0.

- `avif_native` (on by default) Rust AVIF decoder.

- `dav1d` used libdav1d and libavif until 1.0. It is a second name for `avif_native` now.

- `jxlcms` (on by default) Colour management for JXL, in pure Rust.

- `j2k` (on by default) Support for jpeg2000.

</details> 

<details>
<summary>Extended Language Support</summary>

Oculante can support some additional languages such as Arabic, Chinese, Japanese, Korean. This support depends on if your system has a supported font family installed. One supported font family is [Noto Sans](https://fonts.google.com/noto/specimen/Noto+Sans).

### Simplified Chinese

- Heiti SC
- Songti SC
- Noto Sans CJK SC
- Noto Sans SC
- WenQuanYi Zen Hei
- SimSun
- Noto Sans SC
- PingFang SC
- Source Han Sans CN

### Traditional Chinese

- Source Han Sans HK

### Japanese

- Noto Sans JP
- Noto Sans CJK JP
- Source Han Sans JP
- MS Gothic

### Korean

- Source Han Sans KR

### Taiwanese

- Source Han Sans TW

### Arabic

- Noto Sans Arabic
- Amiri
- Lateef
- Al Tarikh
- Segoe UI

</details> 

<details>
<summary>Default Shortcuts</summary>

### Shortcuts:
`mouse wheel` = zoom

`left mouse`,`middle mouse` = pan

`ctrl + mouse wheel` = prev/next image in folder

`Right mouse` pick color from image (in paint mode)

<kbd>T</kbd> = AlwaysOnTop

<kbd>F</kbd> = Fullscreen

<kbd>I</kbd> = InfoMode

<kbd>E</kbd> = EditMode

<kbd>Right</kbd> = NextImage

<kbd>Home</kbd> = FirstImage

<kbd>End</kbd> = LastImage

<kbd>Left</kbd> = PreviousImage

<kbd>R</kbd> = RedChannel

<kbd>G</kbd> = GreenChannel

<kbd>B</kbd> = BlueChannel

<kbd>A</kbd> = AlphaChannel

<kbd>U</kbd> = RGBChannel

<kbd>C</kbd> = RGBAChannel

<kbd>V</kbd> = ResetView

<kbd>Minus</kbd> = ZoomOut

<kbd>Equals</kbd> = ZoomIn

<kbd>Key1</kbd> = ZoomActualSize

<kbd>Key2</kbd> = ZoomDouble

<kbd>Key3</kbd> = ZoomThree

<kbd>Key4</kbd> = ZoomFour

<kbd>Key5</kbd> = ZoomFive

<kbd>LShift</kbd> + <kbd>C</kbd> = CompareNext

<kbd>LShift</kbd> + <kbd>Left</kbd> = PanLeft

<kbd>LShift</kbd> + <kbd>Right</kbd> = PanRight

<kbd>LShift</kbd> + <kbd>Up</kbd> = PanUp

<kbd>LShift</kbd> + <kbd>Down</kbd> = PanDown

<kbd>Delete</kbd> = DeleteFile

<kbd>LShift</kbd> + <kbd>Delete</kbd> = ClearImage

<kbd>RBracket</kbd> = LosslessRotateRight

<kbd>LBracket</kbd> = LosslessRotateLeft

<kbd>LControl</kbd> + <kbd>C</kbd> = Copy

<kbd>LControl</kbd> + <kbd>LShift</kbd> + <kbd>C</kbd> = CopyPath

<kbd>LControl</kbd> + <kbd>V</kbd> = Paste

<kbd>LControl</kbd> + <kbd>O</kbd> = Browse

<kbd>S</kbd> = ScrubBar

<kbd>Q</kbd> = Quit

<kbd>Z</kbd> = ZenMode

</details>
