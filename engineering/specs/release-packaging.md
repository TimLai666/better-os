# Release Packaging Specification

## Goal

支援的 Better OS release 必須能在支援的 Zorin OS 或 Ubuntu 桌面環境安裝，
不要求使用者另外安裝 Rust、編譯器或 GPUI 的 `*-dev` 套件。Release package
本身必須宣告啟動時需要的 runtime dependencies。

## 第一版 release 格式

- 每個版本使用一個 GitHub Release，例如 `v0.1.0`，集中放置所有
  first-party component 的 target-specific `.deb` assets。
- Package asset 命名為
  `<component>_<version>_ubuntu-<release>_<architecture>.deb`，例如
  `better-manager_0.1.0_ubuntu-24.04_amd64.deb`。
- 每個 `.deb` 旁邊發佈對應的 `.deb.sha256` sidecar，供 manifest 的
  `artifacts` variant 驗證。
- 安裝入口是 `apt`，例如
  `sudo apt install ./better-manager_0.1.0_ubuntu-24.04_amd64.deb`。
- 每個支援的 Ubuntu release 必須在相容的 build environment 產生自己的
  artifact。較新的 host 產出的 binary 可能要求較新的 `libc6`，不能直接標成
  舊版 Ubuntu 的 release。
- 公開 APT repository、套件簽章格式與 release channel 仍未決定，不屬於本規格
  的實作範圍。
- 未來若提供 tarball、AppImage 或其他格式，必須另訂等價的 runtime dependency
  與乾淨系統驗證規格。第一版不把它們當成正式安裝路徑。

## Build-time 與 runtime dependencies

| 類型 | 目前可見的套件 | 規範 |
| --- | --- | --- |
| Build-time | `libfontconfig1-dev`、`libxcb1-dev`、`libxkbcommon-dev`、`libxkbcommon-x11-dev`、`libgstreamer1.0-dev`、`libgstreamer-plugins-base1.0-dev`（測試另需 `gstreamer1.0-plugins-good`） | 只安裝在開發機或 CI，絕不放進 release package 的 `Depends`。 |
| Runtime 範例 | `libfontconfig1`、`libxcb1`、`libxkbcommon0`、`libxkbcommon-x11-0`，以及實際使用的 Wayland runtime libraries | 由每個支援 target、CPU architecture 的最終 binary 與 package metadata 驗證後決定，這份範例不是最終鎖定清單。 |

`RUST_FONTCONFIG_DLOPEN=1` 是 build 與 CI 的設定，不是使用者安裝或啟動
release 時的前置條件。它不會消除桌面程式啟動時對 fontconfig runtime
library 的需求。

Release package 必須符合以下條件：

1. `Depends` 只列出執行時需要的套件，不列任何 `*-dev` 套件。
2. `Depends` 覆蓋最終 binary 實際需要的 X11、Wayland、fontconfig 與其他
   runtime libraries。
3. `apt install ./<package>.deb` 能自動解析並安裝這些 runtime dependencies，
   使用者不需要先照開發文件安裝 linker packages。
4. 每個套件的 control 都有 `Installed-Size`（KiB，Debian policy 5.6.20），
   由 `packaging/build-deb.sh` 的 `add_installed_size` 依 staging 目錄
   （不含 `DEBIAN/`）的 apparent size 算出。`dpkg-deb` 不會自己補這個欄位，
   少了它 dpkg 的 status 檔就沒有大小，Better Files 的應用程式檢視只能顯示
   「這個套件沒有記錄大小」（ticket 128）。`packaging/verify-deb.sh` 對每個
   套件（含 `better-manager-daemon`）都要求它是正整數。

## Bootstrap installer 契約

repository 根目錄的 `install.sh` 是使用者的第一個安裝入口，透過
`https://raw.githubusercontent.com/TimLai666/better-os/main/install.sh` 取得。
它只負責 `better-manager` 與 `better-manager-daemon` 兩個套件，其餘元件由
Better Manager 自己安裝。

這個 script 完全依賴 ADR 0002 的 asset 命名，沒有其他 metadata 可以查：

- 套件檔名必須是
  `<component>_<version>_ubuntu-<release>_<architecture>.deb`，checksum
  sidecar 必須是同名加上 `.deb.sha256`，內容為 `sha256sum` 的輸出格式（第一
  欄是 hash）。
- `release` 只接受 `22.04` 與 `24.04`，`architecture` 只接受 `amd64` 與
  `arm64`。命名規則改變、支援矩陣增減 release 或 architecture，都必須同時改
  `install.sh` 的對應表，否則 installer 會在解析 asset 名稱時直接失敗。
- 最新版本由 GitHub public API 的
  `/repos/TimLai666/better-os/releases/latest` 解析，取 `tag_name` 去掉前置
  `v` 當作版本，再用 `assets[].browser_download_url` 找出對應檔名的下載網址。
  找不到該檔名就報錯，不會自行拼出可能 404 的網址。不需要 `gh`，不需要
  token，也不需要 `jq`（有裝就用，沒裝走 grep/sed 的窄比對）。`GITHUB_TOKEN`
  是選用的，只用來提高匿名 rate limit，只送往 GitHub API。
- 兩個 `.deb` 的 checksum 都驗過之後，才會執行唯一一次特權指令：一個
  `apt-get install` 同時安裝兩個檔案。執行前會把那行指令原文印出來。腳本本身
  是先下載成檔案再執行，README 的一行指令也是這個形式，不是
  `curl | sudo bash`。

Distribution 判斷讀 `/etc/os-release`（不存在時才讀 `/usr/lib/os-release`，與
`better_core::host::read_os_release_under` 同一個順序），但不 source 它。衍生發行版一律以
`UBUNTU_CODENAME` 決定 base：Zorin OS 18 回報的是 `VERSION_ID="18"` 與
`UBUNTU_CODENAME=noble`，也就是 Ubuntu 24.04；Zorin OS 17 是 `jammy`，也就是
22.04。只有 `ID=ubuntu` 且沒有 codename 時才退回讀 `VERSION_ID`。不在支援矩陣
內的系統會被拒絕，並印出實際讀到的欄位值。

其他旗標：`--dry-run` 印出全部步驟且不改動任何東西；`--uninstall` 以一次
`apt-get remove` 移除這兩個套件；`--from-dir <dir>` 改用本地建置好的套件取代
下載，checksum 驗證照舊，這是 CI 用的離線路徑，不是給使用者的安裝方式。重複
執行同一個 release 會回報已是最新並且不要求密碼。

CI 分兩半驗證：`installer` job 在 runner 上跑 `shellcheck`、release 偵測的
fixture 對照表、以及對真實 public API 的 `--dry-run`；package job 用
`--from-dir` 對剛建置出來的 `dist/` 做一次不連網的選檔與 checksum 驗證，真正
會改動機器的安裝、重跑、`--uninstall` 與「checksum 不符就不安裝」則在
`packaging/test-daemon-e2e.sh` 的容器裡執行。

## Release 驗證

每個支援的 distribution release 與 CPU architecture 都必須在乾淨的桌面
環境驗證：

- 基礎環境沒有預先安裝 GPUI 建置所需的 `*-dev` 套件。
- `apt install ./<package>.deb` 成功，且 package metadata 沒有把 build-time
  dependencies 帶給使用者。
- 安裝後檢查 binary 的動態 libraries，不能出現缺少的 runtime library。
- 在支援的桌面 session 中啟動 manager 與 monitor，兩者都不需要額外設定
  `RUST_FONTCONFIG_DLOPEN` 或手動安裝 development packages。
- 發佈的 checksum 與 component manifest 中的 checksum 相符。
- 正式發佈前，Debian control metadata 已填入核准的 maintainer 聯絡方式。
- Package payload 必須包含 root project license 與完整的 Cargo third-party
  license inventory，放在 `/usr/share/doc/<package>/`。

以上任一項未通過，就不能把該 target/architecture 標成支援的 release。
最終 runtime dependency 清單與每次驗證結果必須留在 release 的 build log 或
驗證報告中，避免只靠開發機目前安裝的套件推測。

## 與目前專案狀態的關係

repository 現在提供 `packaging/build-deb.sh` 與 `packaging/verify-deb.sh`，可以在
目前 host architecture 產生並檢查帶有 target-specific filename 的九個 `.deb`：
`better-manager`、`better-manager-daemon`、`better-monitor`（視窗、session
service、command line 與 systemd user unit）、`better-launcher`、`better-files`、
`better-git`（視窗、desktop entry 與圖示，`Depends` 含 `git`）、
`better-touchpad`（含 safe-mode desktop entry）、`better-awake`（service、tray、
settings 視窗、user unit 與兩個 desktop entries）、`better-storage`（service、
doctor、user unit 與 session D-Bus activation file）。套件只安裝 systemd user
unit，不啟用它；啟用是 Better Manager 的 enable 步驟，與 `better-manager-daemon`
的做法一致。CI 以 `ubuntu-22.04-arm64`、`ubuntu-24.04-arm64` 作為 arm64
job 的隔離目錄，但 asset target 仍是 `ubuntu-22.04` 或 `ubuntu-24.04`，因此
兩種架構的檔名都符合同一套 release 命名規則。`better-files-example` 只作為
schema fixture，不列入正式 release matrix。

`better-git` 是第九個套件，從 ticket 78 起由 `build-deb.sh` 建置、`verify-deb.sh`
檢查，第一次發佈在 v0.2.9。從這一版起每個 release 有九個套件、36 個 `.deb` 與
36 個 `.deb.sha256`，加上 `LICENSE` 與 `third-party-licenses.md` 共 74 個 assets。以下各 release 的數字描述的是當時發佈的內容，不隨之改寫。

ticket 325 加了第十二個套件 `better-boot-splash`（ADR 0048）：Better OS 的
plymouth 開機畫面，是 two-step 佈景檔、GRUB 底色檔和 65 張 PNG，沒有執行檔。
佈景檔與圖檔由 `crates/boot-splash-art` 在 `build-deb.sh` 裡依 `packaging/boot-splash/directions/DEFAULT`
指定的設計方向產生，repository 不放 PNG。內容與架構無關，但仍和
`better-shell-adapter` 一樣依 release 與 architecture 各建一份
（`Architecture: amd64` 或 `arm64`），ADR 0002 的 asset 命名、manifest 的四個
variant 與 `install.sh` 的對照表都不用改。`install.sh` 不裝它，它由 Better
Manager 安裝。postinst 把它登記為 `default.plymouth` alternative（priority 300），
prerm 移除，並在選中的佈景改變時，於 transient system unit 裡重建每個 kernel 的
initramfs。`Depends` 是 `plymouth, plymouth-label, initramfs-tools`。
`verify-deb.sh` 檢查它只裝佈景檔、圖檔與授權檔、七個 mode 的 `UseEndAnimation=false` 與
maintainer scripts；`packaging/boot-splash/container/run.sh` 在 CI 的容器裡
實際安裝、移除並讀每個 initramfs。第一個同時帶它與 `better-os-session` 的
release 有 46 個 `.deb`、46 個 `.deb.sha256`，共 94 個 assets。

ticket 106 加了第十個套件 `better-shell-adapter`：Better OS 共用的 GNOME Shell
擴充（ADR 0018），只有三個檔案、沒有執行檔，不是 catalog 裡的元件，沒有
manifest。`better-manager` 以 Recommends 帶 `better-shell-adapter (= 版本)`（用 Depends 會讓 Better Manager 透過特權服務的自我更新失敗，因為那裡只裝一個 `.deb`，adapter 也不在任何 apt 來源裡），並自己帶
window attention 服務（`/usr/libexec/better-window-attention`、user unit 與
session D-Bus activation file）。`install.sh` 在 release 有這個套件時一起安裝，
release 沒有時（v0.2.12 以前）照舊只裝兩個。第一個發佈 `better-shell-adapter` 的
release，要在 `components/manifests/better-manager.yaml` 每個 artifact 底下加上
`companions`（`package: better-shell-adapter`、該 release 的 URL、checksum 與
asset 名稱），和 checksum 一樣在 release 公開、重新下載驗證後才寫回；之後 Better
Manager 的應用程式內更新就會透過特權服務，在同一個 apt 交易裡一起安裝 adapter
（ADR 0018）。下一個帶它的 release 會有 40 個
`.deb`、40 個 `.deb.sha256`，共 82 個 assets。

ticket 203 加了第十一個套件 `better-os-session`：Better OS 工作階段的啟動程式
（`/usr/libexec/better-os/session/start`）、GDM 列出的工作階段檔、systemd user
target 與 COSMIC daemon、Fcitx 5 的 unit、dconf profile、portal 設定，以及工作
階段給 COSMIC 設定的預設值。它只給 Ubuntu 24.04 底的系統（ADR 0038：System76
給 22.04 的合成器是 2025 年 1 月的 alpha），所以 `build-deb.sh` 與
`verify-deb.sh` 在 `ubuntu-22.04` target 不建也不檢查它，CI 只在 24.04 的兩個
job 要求它。它 `Depends` 那 14 個來自 System76 來源的套件，那個來源由
`manager-daemon` 加上（ticket 204），所以沒有那個來源時 `apt install ./` 它會因
相依套件找不到而失敗，這是預期的。帶它的第一個 release 會有 42 個 `.deb`
（24.04 兩種架構各多一個）、42 個 `.deb.sha256`，共 86 個 assets。`install.sh`
不裝它。

第一個 release 發布於
[`v0.1.0`](https://github.com/TimLai666/better-os/releases/tag/v0.1.0)，由
merge commit `3a6d98b73b838c5a2c0d94404ae9313844009e56` 的 post-merge CI run
[`30650287246`](https://github.com/TimLai666/better-os/actions/runs/30650287246)
產生，只包含 `better-manager` 與 `better-monitor`。

第二個 release 是
[`v0.2.0`](https://github.com/TimLai666/better-os/releases/tag/v0.2.0)，由 merge
commit `96b46f11e814bd4088f630c9c19727e45af9132f` 的 post-merge CI run
[`33389237001`](https://github.com/TimLai666/better-os/actions/runs/33389237001)
產生，包含全部八個套件，共 32 個 `.deb` 與 32 個 `.deb.sha256`，涵蓋 ubuntu
22.04 與 24.04 的 amd64 與 arm64。`better-monitor` 因為 payload 在 ticket 36
變寬，已隨那次一起升版，同一個版號不再對應兩種內容。

第三個 release 是
[`v0.2.1`](https://github.com/TimLai666/better-os/releases/tag/v0.2.1)，由 merge
commit `8dc9c7eede37917d5af527a0d8df17e84213b48b` 的 post-merge CI run
[`33871736272`](https://github.com/TimLai666/better-os/actions/runs/33871736272)
產生，同樣是八個套件、32 個 `.deb` 與 32 個 `.deb.sha256`。這是 patch release，
唯一變動的 payload 是 `better-touchpad`：它現在會安裝 GNOME Shell adapter
extension `touchpad-adapter@betteros.org` 與 `better-touchpad-gestured` 服務。

第四個 release 是
[`v0.2.2`](https://github.com/TimLai666/better-os/releases/tag/v0.2.2)，由 merge
commit `b5f6e34edad24e199181ce131f4c8a5b490c7fbe` 的 post-merge CI run
[`33942768617`](https://github.com/TimLai666/better-os/actions/runs/33942768617)
產生，同樣是八個套件、32 個 `.deb` 與 32 個 `.deb.sha256`。唯一變動的 payload 是
`better-manager`：它帶進可更新的 component catalog（ADR 0013）。這一版也是
`install.sh` 一行安裝指令第一次隨 release 一起提供。

第六個 release 是
[`v0.2.3`](https://github.com/TimLai666/better-os/releases/tag/v0.2.3)，由 merge
commit `056eaad78f2fc60603335b2d66f10006e39ab0f8` 的 post-merge CI run
[`33955547574`](https://github.com/TimLai666/better-os/actions/runs/33955547574)
產生，同樣是八個套件、32 個 `.deb` 與 32 個 `.deb.sha256`。這是 patch release，
修的是一台實機回報的四個問題：first-run 頁面的中文版面塌陷、每個視窗都沒有
titlebar 也拖不動、所有應用程式都沒有圖示，以及視窗沒有設定 `app_id`，dock 與
應用程式清單因此對不到它的 desktop entry。變動橫跨每個 GUI 套件，不是單一元件。

再上一個 release 是
[`v0.2.4`](https://github.com/TimLai666/better-os/releases/tag/v0.2.4)，由 merge
commit `42be13da18466d302b761aed4b8e9156f99282d8` 的 post-merge CI run
[`33970875135`](https://github.com/TimLai666/better-os/actions/runs/33970875135)
產生，同樣是八個套件、32 個 `.deb` 與 32 個 `.deb.sha256`。這也是 patch release，
修的是同一台 Zorin 18 實機在 0.2.3 上回報的第二輪問題：daemon 只讀 `VERSION_ID`
判斷 host release，Zorin 18 因此被判成 release 18，所有安裝一律被拒；0.2.3 才剛
加進來的六個圖示其實是看不見的，因為 gdk-pixbuf 靠檔案開頭的位元組挑 loader，而
XML 宣告與 `<svg>` 之間的授權註解把根標籤推出了那個範圍；拒絕畫面把 service 自己
給的理由吞掉；以及每次開視窗都會出現的 `there is no reactor running` panic。

圖示那一項同時改了 `verify-deb.sh`：它原本只檢查 desktop entry 的 `Icon=` 指到的
檔案有沒有被同一個套件帶進去，現在還會確認 `<svg` 出現在檔案的前 100 個位元組
以內。檔案存在與 loader 認得是兩件事，前者過關不代表後者成立。

上一個 release 是
[`v0.2.5`](https://github.com/TimLai666/better-os/releases/tag/v0.2.5)，由 merge
commit `00936c371b06447bbdafc0df5791a8f3d428b00b` 的 post-merge CI run
[`34008382468`](https://github.com/TimLai666/better-os/actions/runs/34008382468)
產生，同樣是八個套件、32 個 `.deb` 與 32 個 `.deb.sha256`。這是 patch release，
內容是 ticket 44 與 45：元件頁面不再把 catalog 的版本當成已安裝版本、失敗紀錄
會說出 service 給的理由並提供 planner 接受的重試、由 dpkg 安裝的元件會被納管
（`InstallProvenance::Dpkg`，不偽造 artifact 或還原點），詳細頁面有移除動作而
移除自己在 `manager-core` 就被拒絕，以及 client 與 daemon 共用
`crates/better-core/src/host.rs` 的主機判斷。

這一版有一個對 manifest 契約的行為變更。先前 client 一律從 `MockPlatform`
規劃，任何機器都報告 Ubuntu 24.04 amd64；現在 distribution 取 `/etc/os-release`
的 `ID` 原值，Zorin 主機就是 `zorin`，不是它的 Ubuntu base。Ubuntu 版本仍由
`UBUNTU_CODENAME` 解析，衍生發行版一律以 base 判斷，這部分沒變。影響落在
`targets.distributions` 的比對上：只寫 `[ubuntu]` 的第三方 manifest 在 Zorin
主機上會被拒絕，要支援就必須列出 `zorin`。七份 first-party manifest 都已經同時
列出 `zorin` 與 `ubuntu`。

上一個 release 是
[`v0.2.6`](https://github.com/TimLai666/better-os/releases/tag/v0.2.6)，由 merge
commit `3c8f2a08684aacb152229ed0d567274276b1949b` 的 post-merge CI run
[`34019971299`](https://github.com/TimLai666/better-os/actions/runs/34019971299)
產生，同樣是八個套件、32 個 `.deb` 與 32 個 `.deb.sha256`。這是 patch release，
內容是 ticket 46、47、48。

其中 ticket 47 是 release 契約自己會踩到的一項：daemon 的健康檢查從套件名稱推出
`/usr/bin/<元件名>`，而 `packaging/build-deb.sh` 建出來的八個套件裡有三個不裝同名
執行檔——`better-awake`、`better-storage` 與 `better-manager-daemon`——所以這三個
套件在任何機器上都裝得起來、檢查不過、然後被還原。判準改成問 dpkg：套件已安裝，
且 `dpkg-query -L` 列出的每個路徑都在。這連帶影響 packaging 的一個假設：`.deb` 裝
在 `/usr/share/doc/<package>/` 的 `THIRD-PARTY-LICENSES.md` 在精簡映像上會被
`--path-exclude` 丟掉，卻仍留在 dpkg 的檔案清單裡，所以健康檢查必須讀 dpkg 自己的
設定才能分辨「被設定成不要裝」與「不見了」。

上一個 release 是
[`v0.2.7`](https://github.com/TimLai666/better-os/releases/tag/v0.2.7)，由 merge
commit `adb3f44e26fc6eae7a970b08f4f4100a5634bbfb` 的 post-merge CI run
[`34039904348`](https://github.com/TimLai666/better-os/actions/runs/34039904348)
產生，同樣是八個套件、32 個 `.deb` 與 32 個 `.deb.sha256`。這是 patch release，
內容是 ticket 49。

其中兩項改到 packaging 自己的契約。`better-manager` 套件從這一版起同時安裝
`/usr/bin/better-manager`（視窗）與 `/usr/bin/better-manager-cli`（命令列）：先前
`build-deb.sh` 只裝 `manager-gui`，命令列根本沒被打包，所以在終端機打
`better-manager catalog status` 打開的是一個不會結束的視窗，從終端機看就是 hang。
命名沿用 `better-monitor` 既有的切法，並成為「同一個元件同時出視窗與命令列」的通則。

另一項是 zbus 的 I/O backend。它是 compile-time 的 cargo feature，而 cargo 會把同
一次 `cargo build` 涵蓋到的所有 package 的 feature 聯集起來——`build-deb.sh` 正是
把服務與視窗放在同一次 build——所以只要有一個 crate 要求 `zbus/tokio`，那個 flavor
就會被編進旁邊每一個 GPUI 視窗，而 gpui 的 `ashpd` 與 `accesskit_unix` 各自在沒有
tokio runtime 的執行緒上開自己的連線，於是每個視窗啟動都 panic。整個 workspace 已
移回預設的 `async-io`，`crates/manager-platform/src/flavor.rs` 會在該 feature 回來
時讓 build 失敗並指出檔案與行號。這是 packaging 層要記住的事實，不只是某個 crate 的
選擇：只要建置方式維持「一次 build 同時產出服務與視窗」，任何一個 crate 的 feature
都是全體的 feature。

上一個 release 是
[`v0.2.8`](https://github.com/TimLai666/better-os/releases/tag/v0.2.8)，由 merge
commit `6e5737e793d6392ae0d677b92f07b6856ce3f9d5` 的 post-merge CI run
[`36292358182`](https://github.com/TimLai666/better-os/actions/runs/36292358182)
產生，同樣是八個套件、32 個 `.deb` 與 32 個 `.deb.sha256`。這是 patch release，
內容是 ticket 50 到 62，另外加上 Performance mode 暫不提供，以及配合 clippy 1.98
的修正。

跟 packaging 有關的是命令列的名字。從這一版起，每個視窗都會回答 `--help` 與
`--version`，遇到不認得的參數就以 exit 2 拒絕。`better-monitor` 視窗會指向
`better-monitor-cli`，兩個命令列在 `--help` 與錯誤訊息裡印的也是安裝後的名字
`better-monitor-cli` 與 `better-manager-cli`，不再印成視窗的名字。套件裝到
`/usr/bin` 的名字沒有變，變的是程式自己說出來的名字終於和套件一致。

上一個 release 是
[`v0.2.9`](https://github.com/TimLai666/better-os/releases/tag/v0.2.9)，由 commit
`1884b7de1e05f1a4ddd5bc71ac9396b127097e23` 的 CI run
[`43062983687`](https://github.com/TimLai666/better-os/actions/runs/43062983687)
產生，九個套件、36 個 `.deb` 與 36 個 `.deb.sha256`，共 74 個 assets。這是 patch
release，內容是 ticket 63 到 75，加上第一版的 Better Git（ticket 77、78）。

跟 packaging 有關的有兩件事。第一，`better-git` 是新套件，`Depends` 含 `git`，
desktop entry 以視窗的 `app_id` 命名為 `io.betteros.Git.desktop`。第二，CI 安裝
系統相依套件的步驟從這一版起會重試五次：連續八次 run 都因為 runner 解析不到
Ubuntu 的 mirror 而失敗，跟這個 repository 的程式無關。這次 installer job 卡在
`apt-get update` 直到六小時的上限被取消，重跑後才變綠，所以 release 用的是同一個
run 重跑後的結果。

上一個 release 是
[`v0.2.10`](https://github.com/TimLai666/better-os/releases/tag/v0.2.10)，由 commit
`c938bfe2f8caf100eb57fffc03976a82d1ca8752` 的 CI run
[`43240521695`](https://github.com/TimLai666/better-os/actions/runs/43240521695)
產生，同樣是九個套件、36 個 `.deb` 與 36 個 `.deb.sha256`，共 74 個 assets。內容是
ticket 79：Better Manager 安裝、啟用、更新、還原元件時會啟動它的 systemd user
unit，開啟時會把已啟用卻沒在跑的元件啟動起來。套件本身沒有改變打包方式，unit
仍然以停用狀態安裝，由 Better Manager 啟用。

目前的 release 是
[`v0.2.17`](https://github.com/TimLai666/better-os/releases/tag/v0.2.17)，由 commit
`16fb0559a86b00d81b671f88d6f13fdc99a96c61` 的 CI run
[`44984317767`](https://github.com/TimLai666/better-os/actions/runs/44984317767)
產生，十個套件、40 個 `.deb` 與 40 個 `.deb.sha256`，共 82 個 assets。內容是
ticket 90、101、129、130、131、132、134、136、138、140、141、145、146、147、170、171、
172、174、175、207、258、272、295。打包方式沒有改變。重新下載的 40 個套件和 CI
產物逐位元組相同，40 個 manifest checksum（含 `better-shell-adapter` 與
`better-manager-daemon` companion 各 4 個）都從下載回來的檔案重算。

上一版是
[`v0.2.16`](https://github.com/TimLai666/better-os/releases/tag/v0.2.16)，由 commit
`1301ba2e6a1b062d508b0dbbd43a0a7e15952861` 的 CI run
[`43853640912`](https://github.com/TimLai666/better-os/actions/runs/43853640912)
產生，十個套件、40 個 `.deb` 與 40 個 `.deb.sha256`，共 82 個 assets。內容是
ticket 85、86、87、88、89、124、125、126、127、128，以及 Better Files 的磁碟圖示與我的最愛修正。
打包方式新增：每個套件都帶 `Installed-Size`，`better-manager` 的 manifest 把
`better-manager-daemon` 也列為 companion。重新下載的 40 個套件和 CI 產物逐位元組
相同，40 個 manifest checksum（含 `better-shell-adapter` 與 `better-manager-daemon`
companion 各 4 個）都從下載回來的檔案重算。

上一版是
[`v0.2.15`](https://github.com/TimLai666/better-os/releases/tag/v0.2.15)，由 commit
`d965138c9b39c78779f73d7b6fa2a9d91f40094b` 的 CI run
[`43683907528`](https://github.com/TimLai666/better-os/actions/runs/43683907528)
產生，十個套件、40 個 `.deb` 與 40 個 `.deb.sha256`，共 82 個 assets。內容是
ticket 117、122、123、watch hub 的修正、Better Git 同步按鈕移到右側、Better Files
新視窗開在家目錄。打包方式沒有改變。重新下載的 40 個套件和 CI 產物逐位元組相同，
32 個 manifest checksum 與 4 個 `better-shell-adapter` companion 都從下載回來的檔案重算。

上一版是
[`v0.2.14`](https://github.com/TimLai666/better-os/releases/tag/v0.2.14)，由 commit
`e57a7d0237a84e3e80f2410a7d459e7313ff4c5c` 的 CI run
[`43622709852`](https://github.com/TimLai666/better-os/actions/runs/43622709852)
產生，十個套件、40 個 `.deb` 與 40 個 `.deb.sha256`，共 82 個 assets。內容是
ticket 106、108、110 到 116、118 到 121。打包上的變化：第一次發佈
`better-shell-adapter`；`better-manager` 帶 window attention 服務與它的 user unit，
manifest 的每個 artifact 都寫上 `better-shell-adapter` 這個 companion，之後
Better Manager 的自我更新會在同一個 apt 交易裡一起安裝它；GUI 套件 Recommends
`libgtk-4-1` 與 `libadwaita-1-0`。

`packaging/build-deb.sh` 從 0.2.4 開始會先清掉 `dist/` 裡上一次建置留下的
`.deb` 與 `.deb.sha256`。`verify-deb.sh` 用不含版號的 glob 挑套件，同一個元件
match 到兩個檔案就直接失敗，所以升版後留在 `dist/` 的舊套件會讓 verifier 掛
掉，而且錯誤訊息指的是元件名稱，不是那個殘留檔案。只清最上層的套件檔與
sidecar，`dist/` 底下的暫存子目錄屬於其他工具，不動。

每次 release 都是所有 asset 從公開 release 重新下載、逐一驗證 checksum 之後，
才把數值寫回八份 component manifest。升版當下 manifest 內的 checksum 描述的是
上一個 release 的檔案，因此 release branch 上會先換回 placeholder，等新 release
公開後再寫入真值。

Debian metadata 使用核准的
`TimLai666 <tim930102@icloud.com>`
maintainer，root project license 為 GPL-3.0-or-later。第三方授權清單由
`packaging/generate-third-party-notices.sh` 從 locked Cargo dependency graph
產生，並由 package verifier 檢查套件內的 notice files。
