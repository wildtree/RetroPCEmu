# emu — 部品を組み合わせて作るレトロ PC エミュレータ

マシンを「部品 (デバイス)」と「配線」の定義ファイル (TOML) で記述し、ビルドし直さずに
組み合わせを変えられるエミュレータ基盤です。

| マシン | 定義 | 状態 |
|---|---|---|
| NEC PC-8801FH | `machines/pc8801fh.toml` | N88-BASIC V2.3 の起動・入力・グラフィック・OPN の発音、V1 / V2 のディスクのゲームを確認。CPU とメモリの速さは実機の計測値に合わせてある。サウンドボード II (OPNA)、PCG-8100 / 8200 / 8800 を付けられる |
| PC-8801FH-IPL | `machines/pc8801fh_ipl.toml` | PC-8801FH (V2) に内蔵の互換 ROM を載せたもの。NEC の ROM なしで、BASIC を使わないディスクのゲームが起動する (SHIBA JINTORI で確認) |
| NEC PC-8001 | `machines/pc8001.toml` | N-BASIC 1.1 の起動、PC-80S31 からのディスク起動、PCG-8100 (表示・3 和音) を確認。RAM は 32KB + 6000h〜7FFFh (この 8KB は実機と異なる) |
| NEC PC-8001mkII | `machines/pc8001mk2.toml` | N80 / N-BASIC の起動・入力・80/40 桁、テープ、320x200 と 640x200 のグラフィックを確認。漢字 ROM ボード (PC-8001mkII-01) 付き |
| NEC PC-8001mkIISR | `machines/pc8001mk2sr.toml` | **ROM での確認はまだ** (手元に実機の ROM も互換 ROM も無い)。SR の画面モード、GVRAM と ALU、パレット、OPN などを資料から定義し、仮の ROM で各ポートと画面の動作だけテストしている |
| NEC PC-6001 | `machines/pc6001.toml` | 互換 ROM (ごかんBASIC) で、起動・入力、テープ (.p6) の CLOAD / CSAVE とゲーム、RAM 16KB / 32KB (設定)、拡張 ROM カートリッジを確認 |
| NEC PC-6001mkII | `machines/pc6001mk2.toml` | N60 / N60 拡張 / N60m-BASIC の起動、全画面モード、PSG、音声合成、テープ (.p6 / .cas)、PC-6031 ディスク、拡張 ROM カートリッジ (EXAS コンパイラなど)、戦士のカートリッジ (XeGrader 体験版) を確認 |
| NEC PC-6601 | `machines/pc6601.toml` | PC-6001mkII に 3.5 インチドライブを内蔵した機種。互換 ROM (ごかんBASIC 66) で、起動メニュー・モード 5、内蔵ドライブの SAVE / LOAD / FILES、ディスクからのゲームの起動を確認 |
| NEC PC-6001mkIISR | `machines/pc6001mk2sr.toml` | 互換 ROM (SYSTEMROM 0.5.3) で、起動メニュー・モード 5 の N66 BASIC、PC-6031SR (1D / 1DD) の SAVE / LOAD を確認。SR BASIC と SR の画面モードは、実際のソフトでは未確認 |
| NEC PC-6601SR | `machines/pc6601sr.toml` | PC-6001mkIISR に 3.5 インチ 1DD ドライブを内蔵した機種。互換 ROM で、起動メニュー・モード 5、1DD の新規ディスクの SAVE / LOAD を確認。未確認のところは PC-6001mkIISR と同じ |
| NEC PC-9801VM2 | `machines/pc9801vm2.toml` | V30、RAM 640KB、16 色ボード、PC-9801-26K、EMS、SCSI ハードディスク (PC-9801-55)、バスマウス、8087 (スイッチ)。実機の PC-9821 (Ap2) から吸い出し、V30 で動くように直した BIOS で、N88-BASIC(86) 2.0、MS-DOS 2.11 / 3.3 / 5.0、2HD と 2DD のゲームの起動を確認。黒い画面のまま進まないゲームも一部ある |
| NEC PC-9801BA | `machines/pc9801ba.toml` | 486DX2 (40MHz、FPU 内蔵)、RAM 640KB + 1〜14MB、16 色、GRCG と EGC、PC-9801-26K、IDE ハードディスク、SCSI ハードディスク (PC-9801-55)、2HD / 2DD / 1.44MB。実機の PC-9821 (Ap2) から吸い出した BIOS と ITF を直さずに使い、MS-DOS 3.3 / 5.0、HIMEM と EMM386、ゲームの起動を確認 |
| NEC PC-9821Ap2 | `machines/pc9821ap2.toml` | 486DX2 (66MHz、FPU 内蔵)、RAM 640KB + 1〜14MB、16 色と 1677 万色中 256 色 (640×400 / 640×480、24.8 / 31.5kHz)、PC-9801-86 相当のサウンド (YM2608 と PCM)、IDE ハードディスク、SCSI ハードディスク (PC-9801-55)、2HD / 2DD / 1.44MB。実機から吸い出した BIOS と ITF で、256 色のメモリも含む起動テスト、MS-DOS 3.3、256 色専用のゲームの起動を確認 |
| PC-9801VM2-COMPAT | `machines/pc9801vm2_compat.toml` | PC-9801VM2 に内蔵の互換 BIOS とフリーフォントの FONT.ROM を載せたもの。NEC の ROM なしで、MS-DOS 3.3 / 5.0 (フロッピーとハードディスク)、BASIC を使わない 2DD のゲーム、MS-DOS 上のゲームの起動を確認。ROM BASIC は無いので、N88-BASIC(86) のディスクは動かない |
| Sharp MZ-700 | `machines/mz700.toml` | モニタ 1Z-009A の起動、キー入力、音、テープからのゲームを確認。PCG-700 (設定) は WESTERN SHOWDOWN で確認 |
| Sharp MZ-1500 | `machines/mz1500.toml` | モニタ 9Z-502M の起動メニュー、クイックディスクの起動・セーブ・ロード、PCG、SN76489 x2 (左右)、MZ-1E05 フロッピーディスクユニットを確認 |
| Sharp X1 | `machines/x1.toml` | X1 の互換 IPL で、ディスク (S-OS SWORD、L-os Angeles) とテープ (.tap) からの起動、PCG、40/80 桁、PSG、FM 音源ボード (YM2151)、キー入力を確認 |
| Sharp X1turbo | `machines/x1turbo.toml` | X1 に漢字 VRAM、400 ライン、高速 PCG、Z80 DMA・SIO・CTC などを足したもの (turbo II も同じ)。X1 の互換 IPL で S-OS SWORD、L-os Angeles (turbo と判定して DMA でディスクを読む) を確認し、『イースII』は最後まで遊べたとの報告をいただいた。手元に turbo の IPL (IPLROM.X1T) が無く、それでの起動は未確認 |
| Sharp X68000 | `machines/x68000.toml` | 初代 (CZ-600C)。シャープが公開した IPL ROM と Human68k 3.02 で、コマンドラインまでの起動、SASI ハードディスクの初期化とそこからの起動、SX-Window 3.1、市販のゲーム (『アンビバレンツ』、マウス操作) を確認。ジョイスティックは未対応 |
| Sharp X68000 XVI | `machines/x68000xvi.toml` | CZ-634C。初代との違いは MC68000 16.7MHz (設定で 10MHz)、RAM 2MB、XVI の IPL ROM、内蔵 SCSI (MB89352)。Human68k 3.02 の起動、`tools/make_x68k_scsirom.py` で作った SCSI ROM でのハードディスクの初期化とそこからの起動を確認 |
| Sharp X68030 | `machines/x68030.toml` | CZ-500C。XVI との違いは MC68EC030 25MHz、RAM 4MB、X68030 の IPL ROM。Human68k 3.02 の起動、`CACHE.X` でのキャッシュの切り替え、SCSI ハードディスクの初期化とそこからの起動、SX-Window 3.1 を確認。FPU (MC68882) は設定で付けられ、FLOAT4.X と X-BASIC の計算で確認。CPU とメモリの速さは推定 |
| Fujitsu FM-7 | `machines/fm7.toml` | MC6809 x2、PSG、FM 音源カード (MB22459)、Z80 カード (MB28021)、2D ドライブ x4、カセット、漢字 ROM、ROM カードスロット。**富士通の ROM での確認はまだ** (手元に無い)。XM7 の互換 ROM (F-BASIC を含まない) で、BASIC / DOS モードのディスク起動を確認 |
| FM-7-COMPAT | `machines/fm7_compat.toml` | FM-7 に内蔵の互換 ROM (ブート ROM・表示サブシステム ROM・漢字 ROM・F-BASIC 互換の Fake-BASIC) を載せたもの。富士通の ROM なしで BASIC とディスク BASIC が使える。富士通のデモテープ、ZAMA ADVENTURE (最後まで)、THE LOST WORLD などの BASIC のゲーム、K コンパイラ、EXAS-FM コンパイラ (ROM カード) が動くことを確認 |
| MSX2 | `machines/msx2.toml` | 日本語版 (V9938、PSG + OPLL、カートリッジスロット x2、2DD ドライブ x2)。MSX BASIC 2.0 / Disk BASIC 1.0、ディスクとテープの読み書き、MSX-DOS2 (Nextor の ROM など)、メガ ROM と SCC、SCREEN 0〜8 とスプライト・VDP コマンド、ジョイスティックを確認 |

名前に `-COMPAT`・`-IPL` の付くものは、必要な ROM をすべて内蔵しています。ほかの機種の ROM は付属しません
(「ROM の置き場所」の節)。できないこと・確かめていないことの詳細は「未実装・要確認」の節にあります。

機種の違いは TOML だけです (PC-6001 のサブ CPU のように、機種固有の部品は
`emu-chips` に 1 ファイル足しています)。PC-8001・PC-8001mkII・PC-8801FH は同じディスクユニット
(`machines/parts/pc80s31.toml`) と PCG (`machines/parts/pcg.toml`) を `[[module]]` で
取り込んでいます。

## 構成

```
crates/
  emu-core      基盤: シグナル, 式言語, アドレス空間/バンク切替, I/O, スケジューラ,
                クロックドメイン, 音声ミキサ, 定義ファイルとモジュールの読み込み,
                デバッガ (ブレークポイント・ステップ実行), 状態のスナップショット。GUI 非依存。
  emu-z80       Z80 CPU と逆アセンブラ
  emu-m6809     MC6809 CPU と逆アセンブラ
  emu-x86       V30 / 8086 CPU (80186 の追加命令と V30 の拡張命令込み) と逆アセンブラ
  emu-m68k      MC68000 / MC68030 CPU と逆アセンブラ
  emu-chips     汎用チップ: i8255, i8253, i8251, i8257, i8237, i8259, uPD3301, uPD765(+D88), MB8877/MB8876(+D88), uPD1990 / uPD4990A,
                YM2203, YM2608 (OPNA), YM2151 (OPM), Z80 CTC, Z80 DMA, Z80 SIO, SN76489, AY-3-8910, YM2413, TMS9918A / V9938 / V9958, RP5C01, Z80 PIO,
                割込みコントローラ, キーマトリクス, ジョイスティック,
                HD63450 (DMAC), MC68901 (MFP), MSM6258 (ADPCM), Z8530 (SCC), MB89352 / WD33C93 (SCSI), SASI / SCSI ハードディスク,
                漢字ROM, ビーパー, クイックディスク (Z80 SIO 込み), MSX のスロット・カートリッジ・テープ,
                テープ (.t77 も), PCG-8100/8200/8800, PC-6001 サブ CPU・画面, FM-7 のシステム・キーボード・VRAM,
                画面部品 (screen, palette, bitplane, char_display, upd3301_text, video_timing)
  emu-pc88      PC-88 専用ゲートアレイ (GVRAM ALU) のみ
  emu-pc98      PC-9801 の画面 (uPD7220 x2、テキスト / グラフィック VRAM、パレット、CG) とキーボード
  emu-x68k      X68000 の画面 (CRTC、ビデオコントローラ、VRAM、スプライト / BG)、I/O コントローラ、キーボード、SASI ポート
  emu-modules   全部品を登録したレジストリと、内蔵するマシン定義・互換 ROM (各フロントエンドが共有)
  emu-asm       互換 ROM のソース (machines/roms/) をビルド時に機械語にする小さなアセンブラ (Z80、MC6809、8086 / V30)
  emu-desktop   Windows / Linux (X11・Wayland) / macOS 用フロントエンド
  emu-web       ブラウザ用フロントエンド (WebAssembly + WebGL, js/glue.js がブラウザ機能の窓口)
  emu-ui        デスクトップ版と Web 版が共有する、指で押せる大きさの部品 (ツールバー, 画面キーボード)
                とデバッグウィンドウ
  emu-mcp       MCP サーバー: AI エージェント (Claude Code など) がマシンを起動・操作・観察・デバッグするための口
packaging/      Windows / Linux / Web / Android (Web 版を WebView に入れた APK) のパッケージ作成
machines/       マシン定義とその書式説明 (machines/README.md)、互換 ROM のソース (machines/roms/)
tools/          ROM 調査用の簡易逆アセンブラ (z80dis.py)、フォント ROM・SCSI ROM・アイコンを作るスクリプトなど
```

### 画面の流れ
1. 画面部品 (テキスト・ビットマップ等) が各自の解像度でレイヤーを描く
2. `screen` 部品が TOML の指定どおりに重ね合わせて **仮想ビットマップ** を作る
3. フロントエンドの presenter がそれをウィンドウに合わせて引き伸ばす
   (スムーズ / シャープ / 整数倍、縦横比補正)

### 他の機種への広げ方
* CPU・チップが既存の部品だけで足りる機種 → TOML を書くだけ
* 新しいチップが要る機種 → `emu-chips` などに 1 ファイル追加して登録
  (例: FM-7 のために CPU の `emu-m6809` を、PC-9801 のために GDC などの `emu-pc98` を足した)。
  アドレス空間は 32 ビットまで扱えます。

## ビルドと実行

### Windows
```
cargo build --release
target\release\emu pc8801fh
```
ROM は `ドキュメント\emu\PC-8801FH\ROM` などに置きます (下記「ROM の置き場所」)。

### Linux (X11 / Wayland)
```
cargo build --release                          # 音あり (libasound2-dev が必要)
cargo build --release --no-default-features    # 音なし (追加パッケージ不要)
target/release/emu machines/mz700.toml
target/release/emu machines/mz700.toml --backend x11   # 表示系を明示する場合
```
Rust 1.85 以上。ウィンドウ周りのライブラリは実行時に読み込むので、ビルドに X11/Wayland の
開発パッケージは不要です。

### Web (ブラウザ)
```
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <Cargo.lock の wasm-bindgen と同じ版> --locked
sh packaging/web/build.sh --font <日本語フォント>
```
`dist/web/` を Web サーバーに置き、http(s) で `index.html` を開きます (ファイルを直接開くと動きません)。
手元で試すなら `python -m http.server -d dist/web` などで十分です。
* ROM は、ページの「システム → ROM とブラウザ内のファイル」で追加するか、ページにドロップします。
  ブラウザ (IndexedDB) の中だけに保存され、サーバーには送られません。
  同じ画面で 1 つずつ削除するほか、その機種の ROM を「すべて削除」(確認あり) や、選んだファイルで
  「すべて入れ替え…」(ファイルを選ばずに閉じれば何も消えません) もできます。
  サーバー側に置く場合は `data/<マシン名>/ROM/` (デスクトップのデータフォルダと同じ並び) に置きます。
  ROM は著作物なので、自分しか見られないサーバーに限ってください。
* **公開する機種を絞る**: `index.html` と同じ場所に `site.toml` を置くと、その機種だけを「機種の選択」に
  出します (例は `packaging/web/site.toml`)。ページを開くたびにサーバーから読むので、置く・書き換える・消すだけで
  反映されます (再ビルド不要。消せば全機種に戻ります)。
  ```toml
  machines = ["pc8801fh.toml", "MSX2"]   # machines/ のファイル名か機種名。先頭が既定の機種
  open_definitions = false               # 「定義ファイルを開く…」を隠し、ドロップや保存済みの定義も使わない
  debugger = false                       # デバッグウィンドウを出さない (Ctrl+F9 も効かない)
  ```
  ファイルが無ければ、これまでどおり全機種が選べ、定義ファイルも開けます。書式の誤りなどで使えないときは、
  通知を出して全機種にします。ビルド時に `--site <ファイル>` で同梱することもできます。
* **サイトに置いた機種定義**: `machines` には、`.toml` で終わるサイト上のパス (index.html からの相対) も書けます。
  ページを開いたときにサーバーから読み、組み込みの機種と同じように「機種の選択」に並べます。定義の中の部品
  (`parts/...`)、キーマップ、画面キーボード、内蔵 ROM (`roms/...`) は組み込みのものを使います。例: 自作ソフトを
  遊んでもらう「SHIBA88」という機種を、ふつうの PC-8801FH-IPL と並べて出す
  ```
  site.toml                       machines = ["machines/shiba88.toml", "pc8801fh_ipl.toml"]
                                  open_definitions = false
  machines/shiba88.toml           machines/pc8801fh_ipl.toml のコピーで name = "SHIBA88" に
                                  (keyboard = "pad" にすると画面キーボードがゲームパッドだけになる)
  data/SHIBA88/media.toml         disk = ["SHIBA88.D88"]、lock_media / lock_roms / lock_download / lock_settings = true、
                                  [insert] fdd0 = "DISK/SHIBA88.D88"
  data/SHIBA88/DISK/SHIBA88.D88
  ```
  ROM・メディアの置き場所とロックは機種名 (`[machine] name`) ごとなので、SHIBA88 だけをロックできます。
  `"*"` は「ほかに書いていない組み込みの機種すべて」で、その位置に並びます。組み込みの機種はそのままに自作の機種を
  足すなら、たとえば次のように書きます (書いた順に並び、先頭が既定の機種)。
  ```toml
  machines = ["machines/shiba88.toml", "*", "machines/another_env.toml"]
  ```
* **リンクで機種を選ぶ**: アドレスの後ろに `?m=<機種名>` を付けると、その機種で起動します (前回使った機種や、
  `site.toml` の先頭の機種より優先)。例: `https://retro.example.jp/?m=SlimeDungeon98`
  * 選べるのは「機種の選択」に並ぶ機種だけです (`site.toml` で絞っていれば、その中だけ)。`media.toml` のロックも
    そのまま効きます。無い名前なら、お知らせを出していつもの機種で起動します。
  * 大文字と小文字は区別しません。定義のファイル名 (`slime98` や `slime98.toml`) でも選べます。
    名前に空白や `&` などがあれば `%20`、`%26` のように書きます (`+` はそのままで構いません)。
  * 「機種の選択」で別の機種に変えると、アドレスの `?m=` もその機種に変わります。
  * インストールしたアプリ (PWA) は `?m=` の付かないページから始まるので、前回使った機種で起動します。
* **サーバー側のディスク・テープ・カートリッジ**: `data/<マシン名>/DISK`、`TAPE`、`SLOT`、`HDD` (ハードディスク) に置いたイメージは、
  「メディア」の各スロットのページの「サーバー ▶」から選べます。Web サーバーはフォルダの一覧を出すとは限らないので、
  一覧は `data/<マシン名>/files.txt` から読みます (`build.sh --data` が書き、後から足したときは
  `sh packaging/web/list_media.sh dist/web/data` で書き直します。サーバーがフォルダの一覧を出すならそれでも見つけます)。
  `data/<マシン名>/media.toml` を置くと、一覧を自分で書いたり、起動時にセットしておくイメージを決めたりできます
  (例は `packaging/web/media.toml`)。ページを開くたび・機種を選ぶたびに読むので、置くだけで反映されます。
  ```toml
  disk = ["SHIBA88.D88"]          # 一覧 (書かなければ files.txt かフォルダの一覧。tape / slot / hdd も)
  [insert]
  fdd0 = "DISK/SHIBA88.D88"       # 起動時に fdd0 に入れる (スロット名 = フォルダ/ファイル)
  ```
  同じ名前のファイルを利用者がブラウザ内に持っていれば (自分で開いた、マシンが書き込んだ)、そちらを優先します。
  サーバーのイメージに書き込むと、その内容は同じ名前でブラウザ内に保存され、次からはそれが使われます
  (サーバーのファイルは書き換わりません)。
* **サーバーのイメージの更新**: ブラウザ内のコピーは、元にしたサーバーの版 (中身のハッシュ) を覚えています。
  開くたびにサーバーのファイルと比べ、更新されていたら `media.toml` の `on_update` に従います。
  全部のファイルに同じ扱いなら、`[insert]` などの表より上に 1 行書きます。
  ```toml
  disk = ["GAME.D88", "SAVE.D88"]
  on_update = "server"       # "ask" (既定): 「新しい版があります」と聞く (新しい版にするとブラウザ内の変更は消える)
                             # "server": 黙って新しい版にする / "local": ブラウザ内のコピーを使い続ける
  [insert]
  fdd0 = "DISK/GAME.D88"
  ```
  ファイルごとに変えるなら、`[on_update]` の表をファイルの最後に置きます (`"*"` は書いていないファイル)。
  ```toml
  [on_update]
  "*" = "server"
  "SAVE.D88" = "local"       # セーブ用ディスクは利用者のものを残す
  ```
  TOML では `[表]` の行より下はすべてその表の中身になるので、ふつうの設定 (`disk`、`lock_media`、`on_update` など)
  は表より上に書きます (表の下に書いてしまっても、これらの設定は表の外にあるものとして読みます)。
  「ブラウザ内のものを使う」を選ぶと、次にサーバーが更新されるまでは聞きません。サーバーに届かないときは
  ブラウザ内のコピーを使います。
* **ロック** (自作ソフトを遊んでもらうためだけのサイトに): `media.toml` に
  ```toml
  lock_media = true    # サーバーのイメージだけ (ファイルを開く・ドロップは不可。ブランクディスク・新しいテープは可)
  lock_roms = true     # サーバーの ROM (data/<マシン名>/ROM) と内蔵 ROM だけ (ROM の追加・ブラウザ内の ROM は使わない)
  lock_download = true # ドライブのイメージをダウンロードできない
  lock_settings = true # 「設定」にマシンの設定 (スイッチ、電池で保持する記憶、RS-232C) を出さない
  ```
  `lock_media` でも、サーバーのイメージどうしなら「サーバー ▶」からいつでも入れ替えられます (複数枚組のディスクなど)。
  と書くと、その機種では利用者のファイルを使えなくなります。ブラウザ内のファイルは、サーバーのイメージと同じ名前の
  もの (マシンが書き込んだセーブなど) だけが使われます。`site.toml` の `machines` と `open_definitions = false` と
  合わせると、決まった機種で決まったソフトだけを動かすサイトになります。`media.toml` が読めない (書式の誤りなど)
  ときは、ロックしたものとして扱います。
  `lock_settings` では、スイッチは定義の `default` のまま動きます (利用者が以前に変えた設定は使いません。ロックを
  外せば戻ります)。「設定」に残るのは速度、ゲームパッド、キー入力 (テープのある機種はテープの速度も) です。
  * メディアのスロットは定義にある部品がそのまま並ぶので、使わないハードディスクなどは、コピーした定義から
    部品 (`[[device]]`) ごと外します。スイッチを「なし」にしてもスロットは残ります。外した部品が出していた信号を
    ほかが使っているときは、代わりに 0 のままの信号を書きます。例: `pc9801vm2_compat.toml` のコピーでは
    `hdd_board` のスイッチと `sasi` の部品を消して
    ```toml
    [[latch]]
    name = "sasi_irq"

    [[latch]]
    name = "sasi_drq"
    ```
* 入れたディスク・テープもブラウザ内に保存され、マシンが書き込んだ内容は数秒ごとに自動で反映されます。
  手元に残すときは「メディア」の各ドライブのページの「ダウンロード」を使います。
  前に入れたファイルは、同じページの「ブラウザ内 ▶」から選び直せます。
* 操作はデスクトップ版と同じツールバーとパネルです (下の「GUI」)。スマートフォンの縦画面のように
  幅が狭いときはボタンの文字を小さくし、それでも入らなければアイコンだけにします。
* 日本語フォントを付けないと表示は英語になります (`--font` に NotoSansJP や IPAexGothic など、
  再配布できるものを指定します)。
* キー入力の前に、日本語入力 (IME) をオフにしてください。音はページをクリックするかキーを押すと鳴り始めます。
* ゲームパッドは、ブラウザの仕様上、ボタンを一度押すと認識されます。
* PWA: https (か localhost) で開くと、アプリとしてインストールできます (Chrome・Edge のアドレスバーの
  インストールボタン、Android の「アプリをインストール」/「ホーム画面に追加」、iPhone の「ホーム画面に追加」)。
  一度開いたページはオフラインでも起動します。サーバー上の ROM (`data/`) も、一度読んだものは手元に残ります。
* アプリの名前: インストールしたときの名前 (とページのタイトル) は `manifest.webmanifest` の `"name"` (正式名) と
  `"short_name"` (ホーム画面などの短い名前) です。既定は `emu`。サイトごとに変えるには、サーバー上の
  `manifest.webmanifest` を書き換えるか、`build.sh --name <名前>` でビルドします。`site.toml` と同じく
  ページを開くたびにサーバーから読むので、書き換えれば次から反映されます (インストール済みのアプリの名前は、
  ブラウザが manifest を読み直したとき、またはインストールし直したときに変わります)。
  例: `emu.example.jp` は既定のまま、`retro.example.jp` は `"name": "retro"` に。
* 更新: サーバーの `dist/web/` を新しいビルドで置き換えると、開いているページ (インストールしたアプリも)
  が次に開いたときか 1 時間ごとの確認で気づき、ツールバーの下に「新しいバージョン <版> があります」と
  「更新して再読み込み」「あとで」を出します。更新すると新しい版でページを読み込み直します
  (マシンの状態はリセットされます。ブラウザ内のディスク・テープ・ROM はそのまま)。
  新しいビルドかどうかは、ページのファイルの中身で決まります (同じ版番号でも、ビルドし直せば更新扱い)。

### Android
Web 版を WebView に入れたアプリ (APK) です。Gradle は使わず、Android SDK のツールで直接作ります。
```
sh packaging/android/build.sh [--font <日本語フォント>] [--data <ROM フォルダ>]
```
`dist/emu-<版>-android.apk` ができます (Android 7.0 以降)。Web 版のビルドに必要なもの (上記) のほかに、
JDK (javac・jar・keytool) と Android SDK の build-tools・platform (Android Studio が入れるもの) を使います。
SDK は `ANDROID_HOME` か、いつもの場所 (`%LOCALAPPDATA%\Android\Sdk`, `~/Android/Sdk`) から探します。
* 署名は、何も指定しなければ Android のデバッグ鍵 (`~/.android/debug.keystore`、なければ作成) です。
  手元の端末に入れるだけならこれで十分ですが、デバッグ鍵は PC ごとに違うので、別の PC でビルドした APK は
  上書きインストールできません (いったんアンインストールが必要で、アプリ内のファイルも消えます)。
  人に配るなら、自分の鍵を一度作り、以後ずっと同じ鍵で署名します (鍵をなくすと更新版を出せません)。
  ```
  keytool -genkeypair -keystore emu-release.jks -alias emu -keyalg RSA -keysize 4096 -validity 10000
  EMU_ANDROID_KEYSTORE=emu-release.jks EMU_ANDROID_KEY_ALIAS=emu EMU_ANDROID_KEY_PASS=<パスワード> \
    sh packaging/android/build.sh
  ```
  鍵ファイルとパスワードはリポジトリに入れないでください。
  端末へは `adb install -r dist/emu-<版>-android.apk` か、APK を端末にコピーして開いて入れます。
* `--aab` を付けると、Google Play に出す形式の `dist/emu-<版>-android.aab` (Android App Bundle) も作ります。
  [bundletool](https://github.com/google/bundletool/releases) の `bundletool-all-<版>.jar` を取ってきて
  `BUNDLETOOL=<その jar>` で指定します。AAB は同じ鍵で jarsigner 署名します。Google Play では
  これが「アップロード鍵」になり (デバッグ鍵は受け付けられません)、配布用の署名は Google Play がします。
  手元で AAB から APK を作って確かめるなら
  `java -jar <bundletool> build-apks --bundle=<aab> --output=emu.apks --mode=universal` です。
* 中身は Web 版と同じです (ROM・ディスク・テープはアプリの中に保存)。「開く…」は Android のファイル選択、
  「ダウンロード」は保存先を選ぶ画面になります。ROM の追加も「ROM とブラウザ内のファイル」から。
* 表示言語が日本語の端末では、端末の日本語フォント (Noto Sans CJK) で日本語表示になります。
  `--font` を付けると、そのフォントを APK に入れて常に日本語表示にします。
* 全画面・画面の自動回転に対応し、回転や外付けキーボードの抜き差しでマシンはリセットされません。
  「戻る」ではアプリは終わらず、ホームに戻るのと同じく裏で状態を保ちます。
* タッチ操作には画面キーボード (⌨ キー) を使います。
* `--data` で ROM を APK に入れられますが、ROM は著作物なので、その APK は自分の端末だけで使ってください。

### GUI

`emu pc8801fh` で起動します (引数なしなら前回のマシン)。パネルの中身 (メディア、設定など) はすべて、
読み込んだマシン定義から自動で作られます。
バージョンは `emu --version` で表示され、タイトルバーと「ヘルプ → キー割り当てとこのソフトについて」にも出ます。

#### メッセージとログ
Windows 版は GUI アプリなので、起動してもコンソールウィンドウは開きません。PowerShell やコマンド
プロンプトから起動したときはそこに表示し、出力をパイプやファイルに向けたときはそちらに書きます
(端末から起動するとプロンプトが先に戻り、その後に表示が出ます)。端末なしで起動したとき
(エクスプローラーなど) は、設定フォルダの `emu.log` に書きます (起動のたびに上書き)。
設定ファイル `settings.toml` で、ログの書き出し先と、ログ用の環境変数を指定できます:
```toml
log_file = "emu.log"    # 相対パスは設定フォルダの中。"" で書き出さない

[env]
EMU_PAD_LOG = "2"       # 下の環境変数を起動時に設定する
```
ログの場所は「ヘルプ → キー割り当てとこのソフトについて」に表示されます。Linux/macOS は端末または
デスクトップ環境の記録に出し、`log_file` を指定したときだけファイルに書きます。

### デバッガ

「システム → デバッガ」(または Ctrl+F9) でデバッグウィンドウが開きます。ウィンドウを開いている間
だけデバッガが有効になり、CPU は 1 命令ずつ止まれる経路を通ります。閉じると元の全速力に戻るので、
ふだんの実行は何も遅くなりません。`EMU_DEBUGGER=1` を付けて起動すると最初から開きます。

ウィンドウを開くとマシンはその場で止まります。上段のボタンで動かします。

| ボタン | キー | 内容 |
|---|---|---|
| 実行 / 停止 | F5 | 走らせる / 止める (ツールバーの一時停止ボタンもこれになります) |
| ステップイン | F11 | 1 命令だけ実行する (CALL の中に入る) |
| ステップオーバー | F10 | 1 命令。CALL は戻ってくるまで走らせる |
| ステップアウト | Shift+F11 | 今のサブルーチンから戻るまで走らせる |
| リセット / 状態を保存 / 状態を読み込み | | 下の「状態の保存と読み込み」を参照 |

左側はレジスタとスタックです。値をクリックすると 16 進で書き換えられ、フラグは文字をクリックすると
そのビットが反転します。「実行履歴」にチェックを入れると、直前に実行した PC が残ります。

右側は 5 つのページに分かれています。

* **逆アセンブル** — PC の周りを逆アセンブルします。左端の ○ をクリックすると実行ブレークポイント
  が付き、行を右クリックすると「ここまで実行」「PC をここにする」「飛び先を見る」が選べます。
  「PC を追う」を外すとアドレス欄やホイールで好きな場所を見られます。
* **メモリ** — 16 進ダンプ兼エディタです。バイトをクリックするとそこにカーソルが付き、16 進を 2 桁
  打つとその場に書き込まれて次のバイトに進みます (1 桁目は `A_` のように出ます)。矢印キー・Tab・
  Enter・PageUp/PageDown でカーソルを動かし (画面の外に出れば表示も追います)、Backspace で 1 つ戻り、
  Esc で編集を終わります。ASCII 欄をクリックしても同じバイトを選べます。見ている空間は CPU と同じ
  ものが既定で、マシンが持つどの空間 (VRAM、サブ CPU 側のメモリなど) にも切り替えられます。
  アドレスの下に、そこが今どの領域に繋がっているか (`r n88rom+0000 / w mainram+0000` のように)
  出るので、バンク切替の確認にも使えます。
* **ウォッチ** — 見ておきたいアドレスを並べて、値を 16 進と 10 進で出し続けます。`E6C0` のように
  入れると 1 バイト、`E6C0:w` なら 2 バイト (リトルエンディアン) です。「変化で停止」でそのアドレス
  への書き込みブレークポイントになります。
* **ブレーク** — ブレークポイントの一覧と追加です。種類は実行 (exec)・メモリ読み (read)・
  メモリ書き (write)・I/O 入力 (in)・I/O 出力 (out) の 5 つ。長さを指定すれば範囲で、値を指定すれば
  「その値のときだけ」、「何回目から」を指定すればその回数だけ素通りします。
* **デバイス** — プロセッサ以外の部品の状態 (`Device::debug_state`) です。

#### サブ CPU のあるマシン

CPU が 2 つ以上あるマシンでは、上段に CPU を選ぶ欄が出ます。レジスタ・逆アセンブル・メモリ・
ステップ実行はすべて選んだプロセッサのもので、そのプロセッサ自身のアドレス空間を見ます
(PC-8801FH のディスクユニットなら `disk.cpu` と `disk.mem`)。ブレークポイントはどちらの CPU の
ものでも効き、当たればマシン全体が止まります。

サブ CPU の作りは 2 通りあり、デバッガでの見え方が違います。

* **本物の CPU として動いているもの** — PC-80S31 ディスクユニットの Z80 のように、定義ファイルに
  `[[device]] type = "z80"` として書かれているものです。CPU 選択に出て、メイン CPU と同じように
  デバッグできます。
* **プロトコルの高さで書いてあるもの** — PC-6001 のキーボード/テープ用 i8049 や X1 のサブ CPU の
  ように、命令単位では動かさず「コマンドを受けて返す」部品として書いてあるものです。実行する命令が
  ないので逆アセンブルはできません。これらは「デバイス」ページに出て、`Device::debug_state` が返す
  内部状態 (受け取ったコマンド、キューの中身、テープの位置など) を見られます。

新しい CPU を足すときは、その CPU のモジュールで `emu_core::debug::CpuDebug` (レジスタ一覧、PC、
アドレス空間、逆アセンブラ) を実装し、`run` の中でデバッガが有効なら 1 命令ごとに
`Ctx::dbg_insn` を呼ぶようにします。ブレークポイント・ステップ実行・停止の仕組みは emu-core 側に
あるので、CPU ごとに書き直す必要はありません。

### 状態の保存と読み込み (スナップショット)

「システム → 状態を保存…／状態を読み込み…」(デバッグウィンドウの同じボタンでも) で、動いている
マシンをまるごとファイルに落とし、あとでそこから続けられます。デスクトップ版は
`<データ置き場>/<機種名>/STATE` に `.emustate` として保存し、Web 版はダウンロードします。

中身はシグナル、全メモリ領域、スケジュール中のイベント、各 CPU のサイクル数、そして全部品の内部
状態です。ディスクやテープの中身そのものは入りません (メディアはマシンの一部ではないため)。かわりに
どのメディアが入っていたかを記録してあり、違うものが入っている状態で読み込むとその旨を知らせます。
ヘッドの位置やドライブの状態は保存されるので、同じディスクを入れたままなら続きから動きます。

別の機種のスナップショットや、そもそもスナップショットでないファイルは、何も触らないうちに断ります。
そこを通ったうえで壊れていたファイルは途中まで読み込んだ状態になることがあるので、そのときは
リセットしてください。スイッチや信号が増減した機種では、それより前のスナップショットは読み込めません。

部品を新しく足したときは、`Device::state` を実装してください。保存と復元が 1 つのメソッドで書けます
(`s.f(&mut self.reg)` を並べるだけで、保存時は書き出し、読み込み時は読み込みます)。
`cargo test` のスナップショットテストが、全機種の全部品について「状態を保存していない部品はないか」
「保存して走らせ、読み込んで同じだけ走らせたとき、画面・メモリ・全部品の状態が一致するか」を
確かめます。

### 電池で保持する記憶 (SRAM・メモリスイッチ・時計)

実機が電池で保持している設定は、終了しても残ります。デスクトップ版は `<データ置き場>/<機種名>/battery.dat` に、
Web 版はブラウザ内に、変わったときだけ自動で保存し、次にその機種を起動したときに読み込みます。

| 機種 | 残るもの |
|---|---|
| X68000 / X68000 XVI / X68030 | SRAM 16KB (SWITCH.X の設定など)、時計 |
| PC-9801VM2 / PC-9801VM2-COMPAT | メモリスイッチ 1〜8、時計 |
| PC-9801BA / PC-9821Ap2 | 上の 2 つと、システムの設定 (ソフトウェア DIP スイッチなど、HELP キーを押しながら起動すると出る設定メニューの内容) |
| MSX2 | 時計 IC の RAM (`SET SCREEN`・`SET BEEP`・`SET TITLE` などの設定)、時計 |
| PC-8001 系、PC-8801FH、X1 / X1turbo、FM-7-COMPAT | 時計 (FM-7-COMPAT は時計 IC の RAM も) |

「時計」は、機種の中で合わせた時刻とホストの時計との差です (合わせていなければホストの時刻のまま)。

初期化は「設定 → 電池で保持する記憶 → 初期化してリセット」です。電池を外したときと同じ状態から起動し直すので、
X68000 の IPL や互換 BIOS が初期値を書き直し、時計はホストの時刻に戻ります。元には戻せません。

* 本体のリセットでは消えません。スナップショットを読み込むと、保存したときの SRAM などに戻り、それが保存されます。
* 読めないファイル (壊れている、別の機種のもの) は使わず、`battery.bad` に名前を変えて残します。
* `--headless` と MCP サーバーは読み書きしません (いつも初期状態から始まります)。
* PC-8801FH の実機の設定メニュー (PC キーを押しながらリセット) と、その内容を覚える回路は再現していません。
  同じ設定は次の「初期設定とディップスイッチ」で変えられ、こちらも保存されます。

定義ファイルでの書き方は [machines/README.md](machines/README.md) の `[[region]]` の `battery`、部品の側は `Device::battery` です。

### 初期設定とディップスイッチ

実機のディップスイッチや設定メニューの項目は、「設定」に項目の名前で並びます。変えた値は機種ごとに保存します。

| 機種 | 項目 |
|---|---|
| PC-8801FH 「初期設定」 | 立ち上げモード、1行あたりの文字数、1画面あたりの行数、システムの立ち上げ (ディスク / ROM)、内蔵FDD I/F、メモリウェイト |
| PC-8801FH 「RS-232C 設定」 | 通信速度、通信方式、X / S パラメータ、ストップ / データビット長、DELコード、パリティ |
| PC-9801VM2 / PC-9801VM2-COMPAT 「ディップスイッチ (SW2)」 | 1行あたりの文字数 (2-3)、1画面あたりの行数 (2-4)、メモリスイッチを保持するか、リセットで初期値に戻すか (2-5) |
| PC-8001 / mkII / mkIISR | RS-232C の通信速度 (実機では本体内のジャンパー。8251 が 16 分周のときの値) |
| PC-8001mkII / mkIISR | メモリウェイト (既定は従来どおり「あり」。実機の出荷時は「なし」) |

* PC-8801FH の実機の設定プログラムは、メイン ROM の 18000h〜1C7FFh にあり、分割された ROM イメージには入っていません。
  項目のうち「拡張スロットタイプ」と「CMD SING の使用」は、ハードウェアへの働きが分からないので入れていません。
* 「通信速度」は RS-232C の実際の速度になります (つなぎ方は次の「シリアルポート」)。ほかの項目は、BASIC が起動時に読む既定値です。
* 内蔵FDD I/F を「禁止」にしたら、「システムの立ち上げ」も「ROM」にしてください。「ディスク」のままだと、BASIC が
  ドライブの返事を 9 秒ほど待ってから起動します。
* 以前の「ディップスイッチ1 / 2」(16 進の数値) で保存した設定は、新しい項目に引き継がれます。`--set dipsw1=…` も使えます。

### シリアルポート (RS-232C)

RS-232C を、ホストのシリアルポートや TCP につなげます (Web 版はシリアルポートだけ)。「設定 → RS-232C」で選び、機種ごとに
保存します。次に起動したときも自動でつなぎます。

| 機種 | 回路と速度の決まり方 |
|---|---|
| PC-8801FH、PC-8001、PC-8001mkII、PC-8001mkIISR | 8251。本体の設定 (通信速度) |
| PC-9801VM2 / PC-9801BA / PC-9821Ap2 | 8251。タイマ (8253) のカウンタ 2 |
| X1turbo | SIO のチャンネル A (1F90h / 1F91h)。CTC (1FA1h) が 2MHz を割る |
| X68000 / XVI / X68030 | SCC のチャンネル A (E98005h / E98007h)。SCC が 5MHz を割る (9600bps の設定は実際には 9765bps) |
| FM-7 | RS-232C カード MB22406 の 8251 (FD06h / FD07h)。カードの DIP スイッチ =「設定 → RS-232Cカード」 |
| PC-6001、mkII、mkIISR、PC-6601、PC-6601SR | 8251 (80h / 81h)。「設定 → RS-232C インターフェイス」で選ぶ (64 分周のときの値) |

MZ-700 / MZ-1500、X1 (turbo でないもの)、MSX2 にはありません (別売りのボードやカートリッジで、作っていません)。

| つなぎ先 | 説明 |
|---|---|
| シリアルポート (Windows、Linux) | USB シリアル変換器など、いまこの PC にあるものが並びます (Windows は `COM3`、Linux は `/dev/ttyUSB0` など)。抜き差ししても、挿し直せばつなぎ直します |
| シリアルポート (Web 版) | 「ポートを選ぶ…」を押すと、ブラウザがポートの一覧を出します。一度選んだものは、次からメニューに並びます |
| TCP で接続する | `host:port` へ接続します |
| TCP で待ち受ける | `127.0.0.1:2323` ならこの PC の中だけ、`0.0.0.0:2323` ならほかの PC からも接続できます。相手は同時に 1 つです |

* 速度・データ長・パリティ・ストップビットは、動いているソフトが設定したものをシリアルポートにも使います。機種のクロックを
  割った端数のある速度 (9615、9765 など) は、2.5% 以内にある標準の速度 (9600) でポートを開きます。
  ポートが対応していない値のときは、メニューにそう表示します。
* RTS・DTR・ブレークはポートにそのまま出ます。CTS・DSR・CD は、既定ではいつも ON とみなします (3 線だけの
  ケーブル向け)。「相手の制御線に従う」を選ぶと、ポートの状態をそのまま伝えます。
* Linux でシリアルポートを使うには、その権限が要ります。Debian や Ubuntu なら
  `sudo usermod -aG dialout $USER` のあとログインし直します。WSL から USB シリアル変換器を使うには、
  Windows の `usbipd` で渡します。仮想ポート (`socat` の pty など) は一覧に出ないので、`settings.toml` の
  その機種の `serial` に `rs232c = "/dev/pts/3"` のように書きます。macOS は TCP だけです。
* Web 版は、Web Serial に対応したブラウザ (PC の Chrome、Edge など) で、https か localhost で開いたページから
  使えます。Safari と Android アプリでは使えません。
  * ポートの名前 (`COM3` など) はページからは分からないので、メニューには `USB 0403:6001 (FTDI)` のように種類を出します。
  * 変換器によっては、挿し直したりページを開き直したりすると、もう一度選ぶ必要があります。
  * データ長は 7 か 8 ビットだけです。速度や形式が変わるときは、ポートを開き直します。
* TCP ではデータをそのまま流します (Telnet の制御コードには対応していません)。「XOFF / XON で受信を止める」を選ぶと、
  ソフトの送る XOFF (13h) で受信を止め、XON (11h) で再開します。N88-BASIC の `TERM "COM:N81XN"` のように、画面の
  表示が受信に追いつかないときに使います。バイナリのデータを送るときは外してください。
* 等速で使ってください。約 1/60 秒ごとにまとめてやり取りするので、すぐの返事を待つ相手とは合わないことがあります。
* N88-BASIC の例: `OPEN "COM:N81NN" AS #1` (ポート名は大文字)
* Human68k の例: `COPY FILE.TXT AUX`、`COPY AUX CON` (速度は `SPEED`)。初期設定は XON / XOFF を使うので、相手が
  対応していなければ「XOFF / XON で受信を止める」を選びます。
* FM-7-COMPAT の F-BASIC 互換 ROM には `COM0:` がありません。機械語や、8251 を直接使うプログラム
  (`POKE &HFD07,&H4E:POKE &HFD07,&H37` のあと FD06h を読み書き) から使えます。
* PC-9801VM2 の速度はタイマ (8253) のカウンタ 2 で決まり、使えるものがシステムクロックで変わります。
  19200bps は 10MHz のときだけ正確に作れます (2.4576MHz ÷ 8 ÷ 16)。8MHz では 1.9968MHz を割るので 9600bps までです。
  BIOS (INT 19h) で選べるのは 75〜9600bps で、それより上はソフトがタイマを直接設定したときだけです。
  115200bps は後の機種 (PC-9821 など) の高速モードのもので、PC-9801VM2 にはありません。

定義ファイルでは `serial_port` をつなぎます ([machines/README.md](machines/README.md))。

### ROM の置き場所
ROM・ディスク・テープは、プログラムとは別に `<データ置き場>/<機種名>/{ROM,DISK,TAPE,SLOT,STATE}`
にまとめます (`STATE` は状態のスナップショット。ハードディスクの新しいイメージは `HDD` にできます)。データ置き場は Windows が `ドキュメント\emu`、Linux が `~/.local/share/emu`
(設定は `~/.config/emu`)、macOS が `~/Library/Application Support/emu` です。
初めて起動したときにフォルダができ、ROM が足りなければその場所を表示します
(「システム > ROM・ディスク置き場を開く」でも開けます)。環境変数 `EMU_DATA_DIR` /
`EMU_CONFIG_DIR` で変えられます。機種名は `[machine] name` (例: `PC-8801FH`, `PC-6001mkII`)。

| 機種 | ROM ファイル |
|---|---|
| PC-8801FH | n88.rom, n88_0.rom〜n88_3.rom, n80.rom, kanji1.rom, kanji2.rom, disk.rom (任意: font.rom) |
| PC-8001 | nbasic.rom (N-BASIC 24KB、ディスク起動には Ver 1.1 以降), font.rom または kanji1.rom, disk.rom |
| PC-8001mkII | pc8001mk2.rom, font.rom または kanji1.rom, disk.rom |
| PC-8001mkIISR | N80_2.ROM (N/N80-BASIC 32KB), N80_3.ROM (N80SR-BASIC 40KB。または N80SR.ROM 32KB + 80SR_4TH.ROM 8KB), 80SRCG.ROM (文字フォント 2KB + ひらがなフォント。無ければ KANJI80R.ROM / KANJI1.ROM の 1000h からのフォント、ひらがなは HIRAFONT.ROM), disk.rom (名前は CSCP に合わせた。実物での確認はまだ) |
| PC-8801FH-IPL | なし (本体・ディスクユニットの ROM、文字フォント、漢字 ROM はすべて内蔵) |
| MZ-700 | ipl.rom, font.rom |
| MZ-1500 | ipl.rom (4KB, 0000h〜の 1Z-009B), ext.rom (6KB, E800h〜の 9Z-502M), font.rom |
| X1 | IPLROM.x1 (IPL, 4KB 以下)、FNT0808.X1 (8x8 フォント 2KB)、FNT1616.X1 (漢字 ROM、4AC00h バイト)、FNT0816.X1 (8x16 フォント 4KB)。フォント 3 つは無ければフリーフォントから作った内蔵のものを使う (`machines/roms/x1/FONTS.txt`) |
| X1turbo | X1 と同じフォルダ (`ROM/X1`、またはデータ置き場の `X1turbo/ROM`)。IPLROM.X1T (turbo の IPL、32KB)、無ければ X1 の IPLROM.x1。フォントは X1 と同じ |
| X68000 | IPLROM.DAT (128KB、シャープが公開した IPL ROM) (任意: CGROM.DAT、768KB の文字フォント。無ければフリーフォントから作った内蔵のものを使う: `machines/roms/x68000/FONTS.txt`) |
| X68000 XVI | IPLROMXV.DAT (128KB、同じく公開された XVI の IPL ROM) (任意: CGROM.DAT は X68000 と同じ。SCSIINROM.DAT、8KB の SCSI ROM。無ければハードディスクは使えない: 「X68000」の節) |
| X68030 | IPLROM30.DAT (128KB、同じく公開された X68030 の IPL ROM) (任意: CGROM.DAT と SCSIINROM.DAT は X68000 XVI と同じ) |
| FM-7 | boot_bas.rom, boot_dos.rom (ブート ROM、512 バイトずつ), fbasic30.rom (F-BASIC V3.0、31744 バイト), subsys_c.rom (表示サブシステム、10240 バイト) (任意: KANJI.ROM、第 1 水準)。ファイル名は XM7 と同じで、XM7 の互換 ROM もそのまま使える |
| FM-7-COMPAT | なし (ブート ROM・表示サブシステム ROM・F-BASIC 互換 ROM・文字フォント・漢字 ROM は内蔵)。データ置き場の `FM-7-COMPAT/ROM` に FM-7 と同じ名前の ROM を置くと、内蔵のものの代わりにそれを使う |
| MSX2 | BIOS2.ROM (32KB, MAIN-ROM), EXT.ROM (16KB, SUB-ROM), DISK.ROM (16KB, TC8566AF 用。松下 FS-A1F 系), KANJI.ROM (256KB, 第 1・第 2 水準) (任意: FMBIOS.ROM、MSX-MUSIC の BASIC) |
| PC-6001 | BASICROM.60 (16KB), CGROM60.60 (4KB) (SUBCPU.60 は使わない) |
| PC-6001mkII | BASICROM.62, VOICEROM.62, KANJIROM.62, CGROM60.62, CGROM60m.62 (任意: 内部句の録音 f40.wav〜f44.wav) |
| PC-6601 | BASICROM.66, VOICEROM.66, KANJIROM.66, CGROM60.66, CGROM66.66 (40 桁表示用のフォント。無ければ CGROM60.66 で代用) (任意: f40.wav〜f44.wav) |
| PC-6001mkIISR | SYSTEMROM1.64, SYSTEMROM2.64 (64KB ずつ。音声・漢字 ROM は SYSTEMROM2 の中), CGROM68.64 (16KB の文字フォント。無ければ同じフォルダの CGROM60.62 + CGROM60m.62 で代用: 互換モードの文字は正しく出るが、SR モードのテキストは正しくない) (任意: f40.wav〜f44.wav) |
| PC-9801VM2 | BIOS.ROM (96KB、E8000h〜FFFFFh の BIOS と N88-BASIC(86)), FONT.ROM (288768 バイト: 8x8 / 8x16 ANK と 16x16 漢字) (任意: SOUND.ROM、26K のサウンド BIOS 16KB。SCSI.ROM、PC-9801-55 の SCSI BIOS 12KB = バンク 0 の 8KB とバンク 1 の 4KB)。PC-9821 などから吸い出した BIOS は、起動部分 (ITF) が 386 以降の命令で書かれているので、そのままでは動かない |
| PC-9801VM2-COMPAT | なし (互換 BIOS と FONT.ROM は内蔵) |
| PC-9801BA | BIOS.ROM (96KB、E8000h〜FFFFFh の BIOS と N88-BASIC(86)), ITF.ROM (32KB、F8000h〜FFFFFh の起動部分), FONT.ROM (PC-9801VM2 と同じ形) (任意: SETUP.ROM (24KB、設定メニュー)、IDE.ROM (8KB、IDE ハードディスクの BIOS。無ければ IDE は使えない)、BASIC_CRT_KB.ROM (32KB)、SOUND.ROM、SCSI.ROM。後の 2 つは PC-9801VM2 と同じ)。PC-9821 (Ap2) から吸い出したものを、VM2 用のように直さずに使う |
| PC-9821Ap2 | PC-9801BA と同じ名前と形の BIOS.ROM・ITF.ROM・FONT.ROM (任意: SETUP.ROM、IDE.ROM、BASIC_CRT_KB.ROM、SOUND.ROM、SCSI.ROM、YM2608 のリズム音源 ym2608_adpcm_rom.bin または 2608_bd.wav などの 6 つの WAV)。FONT.ROM は PC-9801VM2 のものをそのまま使える |
| PC-6601SR | SYSTEMROM1.68, SYSTEMROM2.68, CGROM68.68 (代用は PC-6001mkIISR と同じ) (任意: f40.wav〜f44.wav) |

PC-8801 / PC-8001 / PC-8001mkII の文字 (ANK) は font.rom (2KB の 8x8 フォント) を使い、なければ kanji1.rom の
中のフォント (1000h から) を使います。PC-8801 では漢字 ROM (kanji1.rom) が必須、PC-8001 / PC-8001mkII では
font.rom があれば漢字 ROM はなくてもかまいません (PC-8001mkII では、kanji1.rom があれば漢字 ROM ボードとしても読めます)。

### PC-8801FH-IPL (互換 ROM)
PC-8801FH と同じハードウェアを V2 モード固定で動かし、本体 ROM とディスクユニットの ROM には
このエミュレータ独自のもの (公開されている仕様から書いたもの。NEC の ROM のコードは含みません) を
使います。BIOS や BASIC の機能を呼ばず、ハードウェアを直接扱うディスクのゲーム向けです。
* 本体 ROM (`machines/roms/pc8801fh-ipl/n88.asm`): N88-BASIC V2 がディスクを起動するときと同じ状態
  (80x20 のテキスト、標準 8 色のアナログパレット、テキスト DMA、C000h 以降はメイン RAM、割り込み禁止) に
  してから、ドライブ 1 のトラック 0 セクタ 1 (256 バイト) を C000h に読み込んで実行します。ディスクが
  ないとき・読めないときは、その旨を表示して待ち、入れ替えれば起動します。BASIC はありません。
* ディスクユニット ROM (`machines/roms/pc8801fh-ipl/disk.asm`): PC-80S31 のコマンド 00h〜24h
  (読み書き、データ送信、高速送信、コピー、フォーマット、状態、メモリの送受信と実行、片面/両面など)。
  デバッガ用のコマンド (1Bh〜1Eh) は受け取るだけで、ベリファイ指定 (19h) は覚えるだけです。
  ドライブの状態 (07h) は NEC の ROM と同じく、初期化 (00h) でヘッドがトラック 0 に戻れたドライブ
  (ディスクの有無は問わない) です。ディスクが入っているかは 23h で調べます。
* CPU クロック (4/8MHz) とモニタ (15/24kHz) の切り替え、ディスクの入れ替えはそのまま使えます。
  テープ・N-BASIC・拡張 ROM はありません。ディップスイッチは出荷時の値に固定です。
* 文字フォント (font.rom) と漢字 ROM (kanji1.rom・kanji2.rom) も、フリーフォントから作ったものを
  内蔵しています (下の「フリーフォントから作るフォント ROM」)。データ置き場の `PC-8801FH-IPL/ROM` に
  同じ名前の ROM を置くと、内蔵のものの代わりにそれを使います。
* 動かないもの: N88-BASIC や ROM 内のルーチン (BIOS) を呼ぶソフト、BASIC で書かれたソフト。
  起動プログラムが本体 ROM のディスク読み込みルーチンを呼ぶゲームや、ディスクユニットに送ったコードから
  元のディスク ROM の内部ルーチンを呼ぶゲームも多く、それらも動きません (手元の 12 本ではすべてこの
  どちらか)。ディスクユニットのコマンドとハードウェアだけで読み込むソフト向けです。

### FM-7-COMPAT (互換 ROM)
FM-7 (`fm7.toml`) と同じハードウェアを、このエミュレータ独自の ROM (富士通の公開資料 (FM-7 のシステム仕様書、
F-BASIC 解析マニュアル) から書いたもの。富士通の ROM のコードは含みません) で動かします。ソースは
`machines/roms/fm7/` にあり (MC6809)、ビルド時に `emu-asm` でアセンブルして内蔵します。
* ブート ROM (`boot_bas.asm`・`boot_dos.asm`、共通部分は `boot.inc`): BASIC モードはドライブ 0 のトラック 0
  セクタ 1 を 0100h に読んで実行し (5 回まで再試行)、ディスクが無い・読めないときは F-BASIC のコールドスタート
  (848Bh) へ、BREAK を押しながらならホットスタート (8684h) へ進みます。DOS モードは F-BASIC ROM を切り、同じ
  セクタを 0300h に読んで実行します。ディスクが無ければ読めるまで試し続けます。起動プログラムが呼ぶディスクの
  ルーチン (FE02h リストア、FE05h・FE08h セクタの読み書き。X に BIOS と同じ形の RCB、A に BIOS のエラー番号) も
  あります。
* 表示サブシステム ROM (`subsys_c.asm`): メインとのハンドシェイク (HALT / BUSY / READY の要求 / エラーコード) と、
  資料にある次のコマンド。ほかの番号はエラー 46h を返します。ソフトが直接呼ぶ固定番地のうち、資料の表にある
  E000h (初期化)、E034h (コマンド待ち)、E077h (コマンド番号順の処理番地の表)、E25Eh (全画面消去)、E302h (VRAM
  の範囲を背景色で消す)、E50Bh (4 ビットを 8 ビットに広げる)、FD6Eh〜FD76h (キー入力)、FD9Eh (先行入力を捨てる)、
  FE61h (INTCTL)、EDE3h (カーソルを消して表示を禁止) は同じ働きをします。サブシステムの資料に入出力の書かれた
  ルーチンも、その番地で同じ働きをします: 各コマンドの入口、バッファと VRAM のアドレス (BADR・BVAD・CBADR など)、
  範囲の検査 (CAXCR・GAXCR)、ドットのアドレスと色 (GADDR・GXOFF・LSRD3・GPGETR)、文字の表示 (CDSP)、消去
  (ERSVRM・ERSARA・ERSV・CLRARA)、VRAM のバイト列 (LN〜・LNX〜)、PUT のオーダ (バッファポインタで)、GET の
  カーソル移動とフィールド (CSR・CSL・GETENA・CSHOM0 など)、カーソル表示 (CURON・CURSTP・CURGO)、PF キー
  (INDICT・FUNADR)、キーバッファ (KSTBUF・INCKBX)。ワークエリアのうち資料に番地があるもの (.CY・.CX・.MDRG・
  ..LNC・.TABST など) はその番地に置いています。バッファの 1 行は 40 桁でも 80 バイトです。
  * コンソール: INIT 01h (40/80 桁、20/25 行)、ERASE 02h・ERASE2 0Dh、PUT 03h (制御コードとエスケープ順序、
    色・反転・保護・フィールドの属性、スクロール、ページモード)、GET 04h・GETC 05h (画面エディタでの行入力:
    挿入・削除・行削除・DUP・TAB・単語とフィールドの移動、PF キーの文字列)、文字ブロック 06h〜09h、
    バッファアドレス 0Ah、TAB 0Bh、コンソール制御 0Ch、CONT 64h
  * グラフィック: LINE 15h (線・箱・塗りつぶし)、CHAIN 16h、POINT 17h、PAINT 18h、SYMBOL 19h、色の変更 1Ah、
    ドットブロック 1Bh〜1Eh、グラフィックカーソル 1Fh、CHARACTER LINE 20h
  * キー・タイマーほか: INKEY 29h、PF キーの定義と読み出し 2Ah・2Bh、PF キー割り込みの指定 2Ch、時計とタイマー
    3Dh・3Eh (アラーム・ダウンカウンタで ATTENTION)、TEST 3Fh (メモリ転送・ジャンプ・呼び出し)、7Fh (共有 RAM の
    マシン語を実行)

  XM7 の互換サブシステム ROM と違い、GET / GETC は実際に入力を待ちます。
* 文字フォント (8x8) は美咲ゴシックから作ったものです (`tools/make_fm7_roms.py`、出典は
  `machines/roms/fm7/FONTS.txt`)。字形は富士通のものとは違います。
* F-BASIC 互換 ROM (`fbasic30.asm` と `fb_*.inc`): F-BASIC V3.0 を、文法書と解析マニュアルの記述から書いた
  インタプリタです。ディスク BASIC は実機と同じくシステムディスクから RAM に読み込まれて加わります (下記)。中間コード (予約語のトークン値) と数値の形式
  (整数・単精度・倍精度) は本物の F-BASIC と同じにしてあり、資料にある作業領域とルーチンの番地も同じです。
  * 起動すると「Fake-BASIC Version 3.0」(F-BASIC の偽物なので)、次の行に「Copyright (c) 2026 WILDTREE/CLAUDE」、
    空きバイト数、Ready が出て、画面エディタで直接命令とプログラムを入力できます。
    AUTO・LIST・RUN・NEW・CONT・DELETE・RENUM・EDIT、TRON / TROFF。PF キーは FM-7 のマニュアルの表どおりの
    初期値で始まります (ROM モードと DISK モードで別。86CFh で表から設定)
  * 変数と配列 (整数・単精度・倍精度・文字列)、演算子と関数、IF〜THEN〜ELSE・FOR〜NEXT・WHILE〜WEND・
    GOSUB・ON〜GOTO/GOSUB、DATA / READ、DEF FN、INPUT・LINE INPUT、PRINT USING、ON ERROR / RESUME、
    PEEK / POKE・EXEC・DEF USR / USR、TIME$ / DATE$、INKEY$、MON (M・D・G・R など)、ON KEY・ON INTERVAL・
    ON TIME$ の割り込み
  * 画面とグラフィック (表示サブシステム経由): CLS・LOCATE・COLOR・WIDTH・CONSOLE・KEY、PSET・PRESET・LINE・
    CONNECT・PAINT・SYMBOL・CIRCLE・POINT・GET@・PUT@ (機能は PSET・PRESET・OR・AND・XOR・NOT の語で指定。
    GET@・PUT@ は文字、属性付きの文字 (@A)、ドット (G)、3 プレーン (@A … G) を配列とやりとり)、
    COLOR= (パレット)、PRINT@ (漢字 ROM の 16x16 をグラフィック座標に)。CIRCLE は比率を省くと 0.4495
    (画面で丸く見える値)、開始・終了の角度で円弧 (1 周を超える分は落とす)、F で塗りつぶし。富士通のデモテープが
    頼っているので、LOCATE の行に行数と同じ値 (25 行なら 25) を指定すると最後の行に置き、COLOR= の色は下位 3
    ビットを使う
  * 音: BEEP・SOUND・PLAY (PSG)
  * カセット: SAVE・LOAD (バイナリとアスキー)・LOAD?・MERGE・CHAIN (MERGE・開始行・ALL・DELETE。ALL なしでは
    COMMON に書いた変数と配列だけを渡す。DELETE の範囲に行がなくてもよく、MERGE のファイルがないときは
    プログラムと変数をそのまま残して ON ERROR へ行く)・SAVEM・LOADM・SKIPF・MOTOR、データファイルの
    OPEN・CLOSE・PRINT #・INPUT #・EOF・INPUT$ (`CAS0:`、同時に 1 つ)
  * BIOS (JSR [FBFAh]・F17Dh・00DEh): 資料にある要求番号 (カセット、ディスク、キー入力、画面出力、
    サブシステム、漢字など)
  * ゲームが直接呼ぶ解析マニュアルのルーチン: マシン語のセーブ CE1Bh (番地をスタックに積んで JMP)、
    ロード CF77h (2F0h の LOADM フラグ・2F1h のオフセット・2EEh の即実行フラグ)、BFh のファイルのクローズ
    CE4Bh、全ファイルのクローズ CE81h など。デバイスは 2E6h、ファイル名は 2DDh〜2E5h から取ります
  * 簡略にしているもの: カセットのファイルは同時に 1 つ、プリンタと RS-232C は無し。テープの LOAD は
    飛ばしたファイルに「Skip :名前」、見つけたファイルに「Found:名前」と出します。カセットの記録形式は公開されている FM-7 のテープ形式 (ブロック、ヘッダ、バイナリの
    プログラムは保護フラグ FFh・UNLIST の行番号・メモリ上のテキスト) に合わせています。保護された (FEh) プログラムは
    読めません (Bad File Mode)。プログラムの中の数値は F-BASIC と同じ形で持ちます (FEh・型・値。整数は 01h と
    1 バイトか 02h と 2 バイト、単精度 04h・倍精度 08h はメモリ上と同じ形、GOTO・GOSUB・THEN・ELSE などの後の
    行番号は F2h と 2 バイト、ELSE は「:」ELSE)。DumpListEditor で作ったプログラムもそのまま LOAD・LIST・RUN
    できます。実機のカセットを DumpListEditor で .t77 にした富士通の FM-7 デモテープ (DEMO1、SUB、DEMO2、DEMO21、
    SUB) も、LOAD・LOADM・RUN "DEMO2" (DEMO21 を続けて読む) で読み込んで動きます。プログラムの中の文字列 (定数、
    DATA) は F-BASIC と同じく文字列領域に写さずに指すので、CLEAR 50 のような小さな文字列領域でも動きます。
    LIST は数値を PRINT と同じ形で出す (1E10 は 1E+10、要らない # は付けない) ので、打った文字と
    違うことがあります。実数は正しく丸めて持つので、切り捨てで作られたテキストと最後のビットが違うことがあります。
* ディスク BASIC (`fbdisk.asm`、起動セクタは `fbboot.asm`): 実機と同じく、システムディスクから起動すると
  起動セクタがディスク BASIC を RAM (71D6h〜7FFFh) に読み込み、F-BASIC が DISK モードで立ち上がります。
  起動すると「DISK VERSION」と出て、ドライブの数 (How many disk drives、1〜4、RETURN だけなら 4) と
  ファイルの数 (How many disk files(0-15)、RETURN だけなら 3) を聞き、ドライブごとの FAT の領域とファイルごとの
  バッファ (と LOAD / SAVE 用の 1 つ) をテキスト領域の前に取ってから「Fake-BASIC Version 3.0 (Disk)」を
  出します (そのぶん Bytes Free が減ります。RETURN だけのときの値は実機と同じではありません)。メモリーマップは
  実機の F-BASIC V3.0 (DISK モード) と同じ並びで、ファイルバッファ (先頭は 71D6h の 2 バイトが指す)、テキスト、
  変数…の順に置き、71D5h までがユーザーの領域です (バッファの大きさは実機と同じとは限りません)。システムディスクは次のコマンドで作ります (ファイル名は自由)。
  ```
  cargo run --release -p emu-modules --bin fm7_sysdisk -- FAKEBASIC.d77
  ```
  これを FM-7-COMPAT のドライブ 0 に入れてリセットします。ディスクは F-BASIC の形式 (2D、FAT はシリンダ 1、
  クラスタ 152 個) で、本物の F-BASIC で作ったディスクのファイルも読み書きできるはずです (確かめたのは
  ディレクトリと FAT の形まで)。
  * 既定の装置は `0:`。装置名 `0:`〜 (答えたドライブの数まで) と `CAS0:` を付けられます
  * FILES・SAVE・LOAD・RUN・MERGE・SAVEM・LOADM・KILL・NAME〜AS、DSKINI (未フォーマットのディスクは物理
    フォーマットもする)、DSKF
  * ファイル番号 1〜 (答えたファイルの数まで。カセットも同じ) で OPEN "I"・"O"・"A"・"R" (と FOR INPUT / OUTPUT / APPEND AS)、PRINT #・INPUT #・
    LINE INPUT #・INPUT$・EOF・LOF・LOC、ランダムファイルの FIELD・LSET・RSET・GET・PUT、MKI$・MKS$・MKD$・
    CVI・CVS・CVD、セクタを直接読み書きする DSKI$・DSKO$ (FIELD #0 の領域で)
  * システムディスクのユーティリティ (このエミュレータ用に書いたもの。`machines/roms/fm7/util/` と
    `dfmcd.asm`・`mcopy.asm`): SYSDSK (フォーマットとシステムのコピー。物理フォーマットは DFMCD を 5000h に
    読んで呼び、セクタは順番どおり)、VOLCOPY (ディスクのまるごとコピー。MCOPY を 2000h に読んで 2 トラック
    ずつ。ドライブ 1 台ならそのたびにディスクの入れ替えを促す)、AUTOUTY (起動時に自動で RUN するプログラムと、
    起動時の 2 つの質問への答えの指定。答えを決めておくと質問は出ません)、PFDEF (起動時の
    PF キーの定義)。DFMCD と MCOPY の呼び方は文法書のとおり。AUTOUTY と PFDEF は V3.0 の資料に形式が無いので
    独自で、トラック 0 セクタ 3 の 16〜23 バイトにプログラム名、24 バイトにドライブの数 (0 なら質問する)、
    25 バイトにファイルの数、31 バイト目が「P」なら 32 バイト目からの PF キーの定義を置きます
  * 簡略にしているもの: DSKI$ の値は空文字列
    (読んだデータは FIELD #0 の変数で見ます)。KILL の確認 (Are you sure) は直接モードのときだけです。
  * 起動セクタは F-BASIC ROM がこの互換 ROM (同じビルド) であることを確かめ、違えば ROM モードで起動します。
    ROM を作り直したときはシステムディスクも作り直してください。
* ROM カード: I/O 誌 1984 年 4 月号の EXAS-FM (F-BASIC コンパイラ) のカードと同じ方式のスロット (`cart`) があります
  (FM-7 も同じ)。FDFCh を読むとカードの今の番地の 1 バイト、FDFDh に書くと次の番地、FDFEh に書くと先頭に戻ります。
  イメージ (.rom / .bin、64KB まで) はカードの中身そのままで、データ置き場の `SLOT` に置いてメニューから入れます。
  イメージは付属しません。EXAS-FM V1.1 のイメージは、先頭番地・バイト数・実行番地 (各 2 バイト、9000h・5FFAh・9000h) と
  本体の 24576 バイトです。
  * 使い方: カードを入れ、`CLEAR 300,&H6FFF` のあと雑誌のブートローダを 7000h に置く。プログラムを打ち込み
    (または LOAD し)、`EXEC &H7000`。オプションを聞かれたら RETURN だけでもよい。ソースは消えるので先に SAVE
    しておく。できたオブジェクトは 1000h からで、`EXEC &H1000` で実行し、SAVEM で保存できる
  * コンパイラとオブジェクトは F-BASIC ROM を切って裏 RAM で動き、F180h〜FBF4h の BIOS をそこへ写して使うので、
    互換 ROM の BIOS はこの範囲だけで動くように置いてあります。ほかに D2h の CHRGET、A447h からのエラー
    メッセージ、CIRCLE (E552h)・KILL (EB9Ah)・LOAD (CF31h)・SAVE (CD3Eh)・CLEAR (C77Bh) などの番地も
    解析マニュアルのとおりに呼べます
  * DISK モードでも使えます (コンパイラは 059Fh が 0 でなければ 7100h〜7FFFh をサブシステム側に退避して使う)
* 時計: FM-7 には無いものですが、FM-7-COMPAT には RP5C01 (FD60h〜FD61h) を付けています。F-BASIC 互換 ROM は
  起動時にここから TIME$・DATE$ を取り (年は 2 桁)、TIME$= / DATE$= で書き戻します。時計が無ければ従来どおり
  00:00:00 から数えます。
* 漢字 ROM (`KANJI.ROM`、128KB) は東雲フォントの 16x16 から作ったもので、JIS 第 1 水準と非漢字を、システム仕様書の
  漢字 ROM コード表の並び (JIS コードとは違う 12 ビットの文字番号) で持ちます (`tools/make_fm7_roms.py`)。
* データ置き場の `FM-7-COMPAT/ROM` に同じ名前の ROM (boot_bas.rom・boot_dos.rom・subsys_c.rom・fbasic30.rom・
  KANJI.ROM) を置くと、内蔵のものの代わりにそれを使います。
* 内蔵の ROM は、次のコマンドで ROM ファイルとしてフォルダに書き出せます (フォルダが無ければ作ります)。
  ```
  cargo run --release -p emu-modules --bin fm7_roms -- FOLDER
  ```
  ファイル名は FM-7 と同じ (boot_bas.rom・boot_dos.rom・fbasic30.rom・subsys_c.rom・KANJI.ROM) なので、
  データ置き場の `FM-7/ROM` に置けば FM-7 (`fm7.toml`) でも使えます。
* 確かめたこと: OS-0 (ディスク) の起動画面とコマンドプロンプトが、XM7 の互換 ROM のときと同じに出ること。
  S-OS SWORD (Z80 カード版。「設定 → Z80カード」を「あり」にする) が起動し、DIR、Fuzzy BASIC の読み込みと
  実行 (PRINT、プログラムの入力、LIST、RUN) ができること。
  メイン側に XM7 の互換 ROM (ブート ROM と F-BASIC の場所の BIOS) を使い、サブシステムだけをこの ROM にすると、
  手元のディスクのゲーム 3 本が XM7 のサブシステム ROM のときと同じタイトル画面になること。全部を内蔵の ROM に
  したときのこの 3 本はまだ試していません。
  F-BASIC では、計算・文字列・制御文・配列・PRINT USING・グラフィック・音・カセットへの SAVE / LOAD と
  データファイルの読み書きを確かめています。実際のプログラムでは、富士通のデモテープ、ZAMA ADVENTURE
  (最後まで)、THE LOST WORLD (本編に入るまで)、K コンパイラ、EXAS-FM コンパイラが動きました。

### PC-9801VM2 の SCSI ハードディスク (PC-9801-55)
PC-9801VM2 の ROM フォルダに SCSI.ROM (PC-9801-55 相当の SCSI BIOS、12KB) を置くと、SCSI ID 0〜3 の
ハードディスク (`scsi0`〜`scsi3`) が使えます。PC-9821 (Ap2) の 512KB の ROM では、2 バイトずつの入れ替わりを
直したあとの 14000h〜16FFFh がこれです。

* 新しいディスクは 40 / 100 / 200 / 500MB の `.hdi` (8 ヘッド・32 セクタ・512 バイト)。`.nhd`・`.thd`・512 バイト
  ブロックのベタ (`.hds`・`.hdd`・`.img`) も使えます。この BIOS は 1 台 4096 シリンダ (新しいディスクの形では 512MB) までです。
* MS-DOS 5.0 の FORMAT で「固定ディスク」→「初期化」(物理セクタ長 512 バイト) →「領域確保」とすると、
  そのディスクだけで起動します。物理セクタ長 256 バイトを選んでも、ディスクは 512 バイトのままです。
* MS-DOS 3.3 のインストールディスクも、新しいディスクの初期化と領域の確保をします。
* 割り込みはスイッチ「SCSI 割り込み」(既定 INT1)、DMA はチャネル 0。
* SCSI BIOS は、起動のたびにディスクの回転を待つ時間を取ります (10MHz の V30 で 4 秒ほど。ディスクが無くても
  同じ)。使わないときはスイッチ「SCSI ハードディスクインターフェイス (PC-9801-55)」を「なし」にしてください。

### PC-9801VM2 の数値データプロセッサ (8087)
PC-9801VM2 と PC-9801VM2-COMPAT は、スイッチ「数値データプロセッサ (8087)」で 8087-1 (10MHz まで) を付けられます
(既定は「なし」。変えるとリセットします)。CPU と同じ 8 / 10MHz で動き、割り込みは IR14 (INT 16h) です。

* 付けたことをソフトに知らせるため、メモリスイッチも設定してください。MS-DOS の SWITCH コマンドの
  「数値データプロセッサ」で「接続の有無」を「有」、「クロック周波数」を CPU に合わせて「10MHz」か「8MHz」にし、
  リセットします。「数値データプロセッサ２」は V30 以外の CPU 用なので「無」のままです (SWITCH 3.40 で確認)。
  「メモリスイッチ」(ディップスイッチ 2-5) が「保持する」なら、設定は電池で残ります。
* メモリスイッチを見ずに 8087 そのものを調べるソフト (Turbo Pascal など) は、設定しなくても使います。
* Turbo Pascal 5.0 の `{$N+,E+}` のプログラムで、計算結果と、0 で割ったときの実行時エラーを確かめました。平方根と
  正弦を使うループは 8087 無しのエミュレーションの約 10 倍、単精度の掛け算と足し算のループは約 13 倍の速さでした。

### PC-9801BA
486 の PC-98 です。確かめた ROM は PC-9821 (Ap2) から吸い出したものだけです。

* 初めて起動すると「SET THE SOFTWARE DIP-SWITCH」と出ます。設定がまだ電池に無いためで、次からは出ません。
* SETUP.ROM があれば、HELP キー (End) を押しながらリセットすると設定メニューが出ます。ツールバーの
  「システム」→「押しながら ▶」の「HELP: 設定メニュー」でも出せます。DIP スイッチの代わりで、内容は電池で残ります。
  SETUP.ROM を置いていないときは使えません (選ぶとそこで止まります)。
* vf･1〜vf･5 キーは PC の F11〜F15 です。画面のキーボードにもあります。
* 起動時に「EXTENDED GVRAM ERROR」が出ますが、そのまま先へ進みます。Ap2 の起動テストが、この機種に無い 256 色の
  VRAM を調べるためです。
* 1MB より上のメモリはスイッチ「1MBより上のメモリ」で 1 / 3 / 7 / 14MB から選びます (既定 7MB)。
* IDE ハードディスク (`ide0`) が 1 台使えます。IDE.ROM (8KB) が要ります。新しいディスクは 40 / 80 / 120 / 240 / 500MB の
  `.hdi` (8 ヘッド・17 セクタ・512 バイト)。`.nhd` と 512 バイトセクタのベタ (`.hdd` / `.img`) も読めます。
  ディスクは起動時に調べるので、入れたり作ったりしたらリセットしてください。初期化と領域確保は MS-DOS の
  FORMAT か、システムディスクのインストールコマンドの「固定ディスク」でします。2 台目は、確かめた ITF が
  「無い」と決めているのでつなげません。
* SCSI ハードディスクは PC-9801VM2 と同じです (上の節)。IDE と一緒に使え、両方から起動できるときは MS-DOS の
  起動メニューで選びます。
* ITF.ROM が Ap2 のものなら、「256 色が使える機種」という印を付ける命令だけを読み込み時に変えます
  (ファイルは変えません)。そのままでは、256 色に対応したゲームが無い VRAM に描いてしまうためです。

### PC-9821Ap2
PC-9801BA に 256 色 (PEGC) と PC-9801-86 相当のサウンドを足し、CPU を 66MHz にした機種です。設定メニュー、キーボード、メモリ、
IDE と SCSI のハードディスクは PC-9801BA と同じです (上の節)。

* 256 色は 16 色とは別の 512KB の VRAM で、BIOS (INT 18h) の画面モード切り替え、A8000h・B0000h の 32KB ずつの窓、
  F00000h からの全体の窓、プレーンモードが使えます。
* サウンドは FM・SSG・リズム (YM2608) と PCM の再生です。録音は無音になります。スイッチ「サウンド機能」で切り離せます。
* 256 色専用のゲーム「ランス4.1」を、MS-DOS 3.3C を入れたハードディスクから起動して、本編の画面と音楽を確かめました。

### PC-9801VM2-COMPAT (互換 BIOS) と ROM 吸い出しディスク
PC-9801VM2 (`pc9801vm2.toml`) と同じハードウェア (`machines/parts/pc9801vm2_hw.toml`) を、このエミュレータ独自の
BIOS で動かします。ソースは `machines/roms/pc98/bios.asm` (V30。`emu-asm` の 8086 / V30 アセンブラでビルド時に
アセンブル) で、NEC の ROM のコードは含みません。F8000h〜FFFFFh に置き、E8000h〜F7FFFh (N88-BASIC(86) の場所) は
ROM BASIC の入口 (`machines/roms/pc98/basic.asm`) のほかは空です。
* 起動: 「ピポッ」のあと、メモリを 128KB ずつ検査 (FFFFh と 0000h を書いて読み返す) しながら、NEC の起動部分と同じ形で左上に「MEMORY 640KB OK」まで数え上げ、ドライブ 0・1 の順に、1MB 系 (2HD) と 640KB 系 (2DD) のインターフェイスでトラック 0 の ID を読み、
  1.23MB / 1.2MB / 2DD のディスクは 1024 バイトを 1FC0:0000h に、1.44MB (512 バイトセクタが 16 以上ある 2HD) は 512 バイトを
  1FE0:0000h に読んで、DISK_BOOT (0584h) に DA/UA を入れてから実行します。フロッピーで起動できなければ
  ハードディスク #1・#2 の順にセクタ 0 から 1024 バイトを 1FC0:0000h に読みます (先頭が 00h か E5h なら未フォーマットとして
  飛ばす)。起動プログラムには実機と同じく SS:SP = 0030:00E6h で渡します。どれも起動できなければ「Insert a system
  disk.」を出して待ちます。
* BIOS コール: INT 18h (キーボード 00h〜05h、テキスト画面 0Ah〜1Bh、グラフィック 40h〜43h)、INT 1Bh (フロッピー:
  シーク・ベリファイ・リード・診断リード・ライト・ID リード・フォーマット・センス・リキャリブレート・動作モード (0Eh / 8Eh。40 シリンダの 2D は 1 シリンダを 2 ステップで送る)。DA 90h / 30h (1.44MB) /
  10h と 70h / 50h / F0h。ハードディスク: 下記)、INT 1Ch (カレンダ時計、インターバルタイマ)、INT 09h
  (キーボード: キー状態、シフトキー、16 ワードのバッファ、FD80:0E00h のキーコード表 8 面)、INT 19h (RS-232C
  00h〜06h。受信割り込み INT 0Ch、XON / XOFF のフロー制御、受信時の SI / SO と DEL の扱いを含む。送信時の SI / SO は未対応)。
  INT 1Ah (プリンタ) は何もしません (MS-DOS が INT 1Ah の入口 + 19h に飛び込むので、実機と同じ並びにしてあります)。
* ハードディスク (INT 1Bh、DA/UA 80h・81h はシリンダ CX・ヘッド DH・セクタ DL、00h・01h は DL:CX の相対セクタ):
  SASI インターフェイス (PC-9801-27 相当) のドライブ #1・#2 を、ボードの ROM なしで BIOS が直接動かします。
  リード (06h)・ライト (05h)・ベリファイ (01h)・センス (04h、84h はセクタ長・シリンダ・ヘッド・セクタ数も)・
  イニシャライズ (03h、DISK_EQUIP 055Dh の bit 0・1)・リキャリブレート (07h)・フォーマット (0Dh: トラック、8Dh: ドライブ全体)、
  ほか (リトラクトなど) は何もせず正常終了。データは DMA (チャネル 0) で、セクタの途中までの転送や 64KB 境界を
  またぐ転送 (20h) も扱います。容量はインターフェイスのドライブ種別 (82h) で決まり、5MB (153 x 4)・10MB (310 x 4)・
  20MB (310 x 8)・40MB (615 x 8)、どれも 33 セクタ x 256 バイトです。電源投入時に DISK_EQUIP にドライブを書きます。
  イメージは `.hdi` (Anex86)・`.nhd` (T98-Next)・`.thd` (T98)・ベタ (`.hdd` / `.img`、上の大きさのどれか) で、
  256 バイトセクタのもの。読み込んだ形式のまま書き戻します。「メディア」の「新しいハードディスク」で 5 / 10 / 20 / 40MB の
  未フォーマットの `.hdi` を作れます (MS-DOS の FORMAT の「固定ディスク」で初期化・領域確保して使う)。
  ドライブを 2 台つなぐと、MS-DOS 5 の HDD の起動プログラムは区画を選ぶメニューを出してキーを待ちます (実機どおり)。
* 未実装: グラフィック描画の BIOS (INT 18h 45h〜4Ah)、プリンタ、ROM BASIC。INT 1Eh と
  ROM BASIC の入口 E800:0000h / 0002h は「ROM BASIC is not available.」を出して止まります。N88-BASIC(86) 形式の
  ディスク (トラック 0 が 128 バイトセクタ、ファイルはトラック 35 から。BASIC で書かれたゲームなど) は、IPL が
  ディスク BASIC を読み込んでから E800:0002h に飛ぶので、このメッセージで止まります (実機の ROM が要ります)。
* FONT.ROM はフリーフォントから作ったものです (`tools/make_pc98_font.py`、出典は `machines/roms/pc98/FONTS.txt`)。
  NEC 独自の文字 (2Bh〜2Fh 行、79h〜7Ch 行) は空です。
* ディスクは `.d88` のほか、`.fdi` (Anex86 / NP2 の FDI)、`.hdm` (2HD のベタ。1024 バイト x 8 の
  1,261,568 バイトと、N88-BASIC(86) 形式の 1,021,696 バイト。後者は Greaseweazle の `pc98.n88basic.hd` で
  吸い出したもの)、1.44MB のベタ (`.img` など) が使えます。

**ROM 吸い出しディスク**: 実機 (PC-9801 / PC-9821) を 1.44MB のフロッピーから起動すると、ROM をそのディスクの
ファイル (FAT12。Windows でそのまま読める) に保存するディスクを作れます。
```
cargo run --release -p emu-modules --bin pc98_romdisk -- ROMDUMP.IMG
```
できた 1.44MB のイメージを、DD for Windows などでフロッピーにそのまま書きます (Rufus はフロッピーに書けません)。
起動すると次の順に保存し、1 つ終わるごとに RESULT.TXT (結果と各ファイルの 16 ビット和) も書きます。
プログラムは `machines/roms/pc98/romdump.asm` です。
* WORKAREA.BIN (0000:0000〜05FF)、MEMSW.BIN (メモリスイッチ、A3FE0h〜)、BIOS.ROM (E8000h〜FFFFFh を CPU から見た
  とおり。386 以降の 9821 ではシャドウ RAM の中身のことがあります)、SOUND.ROM (CC000h〜)、FONT.ROM (CG の
  ポート A1h / A3h / A5h / A9h から読んだ 8x16 ANK と 16x16 文字。8x8 は読めないので 0)、EXTROM.BIN (C0000h〜DFFFFh)
* BANK0〜7.BIN: 386 以降の CPU のときだけ、最後に。ポート 043Fh (E0h + 2n) でバンクを選び、FFFF8000h (4GB 空間の
  最上位) から 32KB ずつ読みます。バンク 4 が ITF、5 が N88-BASIC(86)、6・7 が BIOS。最初に見えていたバンクに戻します。
* 確かめたこと: PC-9801VM2-COMPAT で起動し、ファイルが PC から読める形で書かれ、BIOS.ROM・FONT.ROM が内蔵のものと
  一致すること (`crates/emu-modules/tests/pc98_compat.rs`)。386 用の部分 (BANK*.BIN) はこのエミュレータ (V30) では
  動かせないため未確認です。

### フリーフォントから作るフォント ROM
`tools/make_font_roms.py` は、フリーのビットマップフォントから NEC の ROM と同じ配置の font.rom (8x8 の
文字フォント、2KB)・kanji1.rom・kanji2.rom (漢字 ROM、各 128KB) を作ります。NEC の ROM のデータは
含みません。
```
python tools/make_font_roms.py --misaki misaki_gothic.bdf --k16 shnmk16.bdf --a16 shnm8x16r.bdf --out <フォルダ>
```
* 8x8 の英数字・かな・漢字 (円年月日時分秒) は美咲ゴシック (門真なむ氏、https://littlelimit.net/misaki.htm 、
  改変・再配布自由)、漢字 ROM の 16x16 と 8x16 の文字は東雲フォント (The Electronic Font Open Laboratory、
  パブリックドメイン) から取ります。ブロック・罫線・トランプ・制御コード名などの記号はスクリプトで描きます。
* 作ったものは PC-8801FH-IPL に内蔵しています (`machines/roms/pc8801fh-ipl/`、出典は同じ場所の FONTS.txt)。
* ほかの機種でも使えます。データ置き場の `<機種名>/ROM` に置けば、PC-8001 / PC-8001mkII は font.rom
  だけで、PC-8801FH は kanji1.rom (と kanji2.rom) で文字が出ます。字形は NEC のものとは違います。

画面の上には、指でも押しやすい大きめのボタンが並びます (3.5 インチ 640x480 程度の画面でも使える大きさ)。
ボタンを押すと大きなボタンの一覧 (パネル) が開き、「▶」の付いたものは次のパネルへ、「◀ 戻る」で前に
戻ります。パネルの外を押すと閉じます。画面に収まらないパネルは右端のバーが出て、なぞってスクロールできます。

| ボタン | 内容 |
|---|---|
| ⚙ システム | 機種の選択 (machines/ 内の定義を一覧)、リセット (右半分の「押しながら ▶」はキーを押しながらのリセット。下の「押しながらリセット」を参照)、定義ファイルを開く、ROM・ディスク置き場を開く、終了 |
| 💾 メディア | ドライブ・テープ・ハードディスク・拡張 ROM ごとに: 開く / 最近使ったファイル / 再生・停止・録音・巻き戻し (テープ) / 新しいブランクディスク / 新しいハードディスク (容量を選ぶ) / 接続したままにする (ハードディスク。下記) / 複数ディスク入り D88 の選択 / 書き込み禁止 / 上書き保存 / 別名で保存 / 取り出し |
| 🔧 設定 | BASIC モード・CPU クロック・モニタ・DIP スイッチ・PCG など (※印は変更でリセット。初期設定などは別ページ)、速度 (等速〜最大)、テープ動作中は最高速、ゲームパッド、キー入力 (文字 / 位置) |
| 🖥 表示 | なめらか / くっきり / 整数倍、ウィンドウサイズ、表示のしかた (ウィンドウ / 全画面 / 全画面 (バーを隠す) のうち今のもの以外の 2 つ)、操作画面の大きさ (標準 / 大きめ / 特大) |
| ⌨ キー | 画面キーボードの表示・非表示 (タッチパネル向け。下記) |
| ⏸ 一時停止 | 一時停止と再開 |
| ⛶ 全画面 | 全画面にする。全画面中は 🗖 ウィンドウ に変わり、押すとウィンドウモードに戻る |
| ❓ ヘルプ | キー割り当てとこのソフトについて |

* 「表示 → 全画面 (バーを隠す)」は、ツールバーとステータスバーも隠してマシンの画面だけを出す全画面です。
  画面のタップ (クリック) で、2 つのバーが画面の上に重なって出ます (画面の大きさは変わりません)。
  もう一度タップすると隠れます。パネルを開いているときのタップはパネルを閉じるだけです。
  下のキーボードメニューの間もバーが出ます。バーの 🗖 ウィンドウを押すか、ブラウザの Esc などで全画面を抜けると、ウィンドウモードに戻ります。
  このとき「表示」パネルの項目は「ウィンドウモード」と「全画面 (バーを表示する)」になります。
  バーが隠れている間のお知らせは画面の下に小さく出ます。Web 版で全画面にできないとき (Android アプリなど) は
  バーを隠すだけになります。ホットキーの動作 `fullscreen_bare` でも切り替えられます。
  マウスを画面のいちばん上かいちばん下に 0.5 秒ほど止めても、バーが出ます。こうして出たバーは、マウスが
  バー (と開いたパネル) の外に出ると隠れます。
* マウスのある機種 (PC-9801VM2・X68000 など) では、画面をダブルクリックするとホストのマウスがその機種のマウスに
  なります (カーソルは消え、動きとボタンが機種に渡ります)。1 回だけのクリックでは取り込まず、案内を出します。メニューキーか Ctrl+F10 (Web 版は Esc も)、
  ウィンドウからフォーカスが外れると解放されます。これらの機種では全画面 (バーなし) でも画面のクリックではバーは出ないので、
  バーは画面の上下の端にマウスを止めるかメニューキーで出してください。
* キーボードだけでもメニューを操作できます (マウスやタッチパネルのない環境向け)。
  メニューキー (右 Ctrl の隣の ≣ キー) か Ctrl+F10 を押すと、ツールバーのボタンが 1 つ選ばれます
  (前回の位置から)。

  | キー | ツールバーで | パネルの中で |
  |---|---|---|
  | ← → | 隣のボタンへ (端から反対の端へ回る) | 横並びのボタンの間を移動 |
  | ↑ ↓ | ↓ でそのパネルを開く | ボタンを移動 (Tab / Shift+Tab も可) |
  | Enter / Space | パネルを開く。キー・一時停止・全画面 (ウィンドウ) はそのボタンの動作 | ボタンを押す |
  | Esc | メニューを終わる | 前のページへ。最初のページならツールバーへ |
  | メニューキー / Ctrl+F10 | メニューを終わる | メニューを終わる |

  パネルで何かを選んでパネルが閉じると、メニューも終わります。マウスでクリック (タップ) しても終わります。
  メニューの間、キーはマシンに渡りません (離したことだけは渡すので、押されたままのキーは残りません)。
  メニューキーは実機のどのキーにも使っていません (X68000 の XF5 は右 Ctrl+5)。Ctrl+F10 の Ctrl はマシンにも渡りますが、Ctrl だけを押して
  離しても何も起きないので影響はありません (GRAPH に使われている Alt は使いません)。
* ステータスバーの左端の 🔊 を押すと消音 (赤い 🔇)、もう一度で元に戻ります。設定は次回の起動にも残ります
  (デスクトップ・Web・Android 共通)。消音中もマシンは音を出し続けているので、動きは変わりません。
* ファイルをウィンドウにドロップすると、拡張子に合うドライブ/テープに入ります (Shift で 2 台目)。
* ディスクが入っているドライブでも、取り出さずに「開く」「最近使ったファイル」「新しいブランクディスク」や複数ディスク入り D88 の
  選択で、そのまま入れ替えられます。マシンからは、実際に入れ替えたときと同じように、ドライブが 0.2 秒ほど空に見えてから新しい
  ディスクが入ります (X68000 の Human68k は、ドライブが空になったのを見てディレクトリを読み直します)。
* 書き込みのあったディスクは、取り出し・入れ替え・マシン切替・終了時に元のファイルへ書き戻します。
  その前に、セッションごとに最初の 1 回だけ `ファイル名.bak` を作ります。
  書き戻せないとき (書き戻せない形式のテープ、ディスクの空き不足、ファイルが使用中など) は、先へ進む前に
  「別名で保存 / 保存せずに続ける / キャンセル」を尋ねます。別名で保存すると、そのまま続きを行います。
* 設定・最近使ったファイルはマシンごとに保存されます
  (Windows: `%APPDATA%\emu\settings.toml`, Linux: `~/.config/emu/settings.toml`)。
* Ctrl+F12 でウィンドウ全体のスナップショット PNG を設定フォルダに保存します
  (環境変数 `EMU_AUTOSNAP=秒` で自動保存も可能。`EMU_AUTOQUIT=秒` はメニューの「終了」と同じ終了処理を自動で行うテスト用)。
  GUI の動作確認用に、`EMU_TYPE=文字列` (3 秒後からキー入力を再生。`\n` で改行、`` ` `` で 1 秒待つ) と
  `EMU_FAKEPAD=状態@開始:終了,...` (状態は `--pad` と同じ 16 進。仮想のゲームパッドを 1 台足す) 、`EMU_DEBUG_DEVICE=装置名` (その装置の内部状態を 1 秒ごとに標準エラーへ出力。PC-6001mkII の `sub` ならゲーム用キーの値と押下中のキー)、`EMU_FILE_BROWSER=1` (Windows/macOS でもシステムのダイアログの代わりにウィンドウ内のファイル選択を使う)、`EMU_PANEL=名前` (起動時にツールバーのパネルを開く。`system` `media` `slot:fdd0` `settings` `group:setup` `display` `help` など。`EMU_AUTOSNAP` と組み合わせて画面写真に)、`EMU_DEBUGGER=1` (起動時にデバッグウィンドウを開く) もあります。
* キー割り当てはマシン定義の `[[hotkey]]` で決まります (PC-8801FH: F11 で 4/8MHz、F12 でリセット)。
* **押しながらリセット**: 起動時に ROM が見るキーのある機種では、「システム」のリセットの右半分が「押しながら ▶」に
  なります。選ぶと、そのキーを押したままリセットし、ROM が見終わったころに自動で離します (物理キーボードのない
  スマートフォンなどでも使えます)。物理キーは、押したままリセットすれば同じように効きます。

  | 機種 | キー | 働き |
  |---|---|---|
  | PC-8001 / PC-8001mkII / PC-8801FH | STOP | ホットスタート (BASIC のプログラムを残す) |
  | PC-8001mkII | CTRL | N-BASIC で起動 |
  | FM-7 / FM-7-COMPAT | BREAK | ホットスタート (XM7 のブートローダーを ROM の代わりに使っているときは効きません) |
  | MZ-700 / MZ-1500 | CTRL | RAM の 0000h から起動 (テープから読んだ BASIC などが残っていれば再開) |
  | MSX2 | SHIFT | ディスクを切り離して起動 (空きメモリが増える) |
  | MSX2 | CTRL | ドライブを 1 台として起動 (空きメモリが少し増える) |
  | X68000 / X68000 XVI / X68030 | OPT.1 | SWITCH.X の設定にかかわらず、標準の順 (フロッピーが先) で起動 |
  | X68000 XVI / X68030 | CLR | SRAM の初期化 (確認が出る) |
* カーソルキー: PC-8801 は上下左右とも独立したキー。PC-8001 / PC-8001mkII は ↑ と → しかないので、
  ホストの ↓ / ← は SHIFT+↑ / SHIFT+→ として送ります (`machines/pc8001_keymap.toml`)。
* 時計 (uPD1990/4990): 既定はホストの時計をそのまま読みます (ホストのタイムゾーン)。プログラムが
  時刻を設定すると、その差を保ったまま進みます。定義ファイルで `time_source = "emulated"` にすると、
  起動時のホスト時刻から始めてエミュレーション時間で進みます (一時停止・早送りに連動)。
* **画面キーボード** (⌨ キー): その機種のキー配列と刻印のキーボードを画面の下に出します
  (高さはウィンドウの半分まで)。Web 版 (Android アプリも) では、横長の画面 (スマートフォンを横に
  したとき、タブレットなど) だとキーボードを左右に分け、画面の両脇の空きに置きます。画面は中央に高さ
  いっぱいで残り、左手側に 1〜6・Q〜T・A〜G・Z〜B、右手側に 7〜0・Y〜P・H〜L・N〜M と残りのキー
  (スペースは両側に半分ずつ、テンキーのページではテンキーが右) が来ます。キーは両脇の幅に合わせた
  大きさ (狭すぎるときは画面を小さくして、指で押せる幅を確保) で、それでも下に置いたほうが画面が
  大きくなるとき・縦長の画面では、これまでどおり下に出します。「表示 > 画面キーボードの位置」で
  自動 (既定) / 下 / 左右 を選べます (左右でも、画面の残りが無いほど狭いウィンドウでは下)。
  テンキーやカーソルキーまで実機どおりに並べた全キーの配列が入る広さなら、自動ではそれを下に出します。
  キーの位置と刻印 (SHIFT 側の記号、かな、L 字の RETURN など) は実機の写真や図に合わせてあり、CAPS・カナ・INS の
  ランプ (実機では押し込まれたままになるキーの状態も) が点きます。MSX2 は機種ごとに違うので、ソニー HB-F1XD を手本に
  しました。PC-8001mkIISR は mkII と同じ、PC-6001mkII と PC-6601 系は PC-6001mkIISR と同じ配列です。
  キーの前面に描かれたグラフィック文字は省いています。
  ゲームパッドのページも左右に分かれ、左に方向キー、右に A・B と SELECT・START が来ます。スマートフォン・タブレット (指が主なポインタの端末) の Web 版・Android
  アプリでは、ハードウェアキーボードが無ければ最初から開き、つながっていれば閉じたままにします。Android
  アプリは USB・Bluetooth のキーボードの抜き差しを端末から教わり (1 秒ごとに確かめる)、抜けば開き、挿せば
  閉じます。ブラウザはキーボードの有無を知る手段が無いので、英字・数字・スペースが打たれたらキーボードが
  あるとみなして閉じます (カーソルキーや Enter はゲームパッドやリモコンも送るので数えない。端末自身の
  画面キーボードはキーコードを送らないので数えない)。こうした端末では ⌨ キーで開け閉めしても覚えず、
  次に開いたときはまた自動で決めます。パソコンのブラウザとデスクトップ版はこれまでどおり ⌨ キーの設定を
  覚えます。複数の指で同時に押せ (カーソルキーを押したままスペースなど)、
  押したまま指を滑らせると隣のキーに移ります。SHIFT・CTRL・GRPH は 1 回押すと次のキー 1 つにかかり、
  2 回押すと固定、もう 1 回で解除 (別の指で押さえたままなら普通のキー)。マシンをリセットすると、固定も解けます。カナ・CAPS は押すたびに
  ロック / 解除。PC-8801 と PC-8001 は右下のキーでテンキー・カーソルキーのページに切り替わります。
  いちばん下の段の右端の 🎮 キー (英語表示では PAD) で、キーボードの代わりにゲームパッドが出ます。
  左が方向キー、右が A・B ボタン、下に SELECT・START で、⌨ キーでキーボードに戻ります。方向キーは
  押した指を滑らせると (方向キーの外に出ても) そのまま向きが変わり、斜めは軸の間の 30° です。A と B は
  指を滑らせて押し替えられ、方向キーと両方のボタンを同時に押せます。ボタンは実物のゲームパッドの
  ボタン 1・2・7・8 にあたり、「設定 > ゲームパッド」の設定どおりジョイスティック 1 に、またはキーの
  割り当てでキーとして送ります (ジョイスティック 1 に実物のパッドもあれば両方を合わせたものになる)。
  つまり実物のゲームパッドと同じ扱いで、ジョイスティックの無い機種や非対応のソフトではキー割り当てを選びます。
  マシン定義で `[machine] keyboard = "pad"` とすると、画面キーボードはゲームパッドだけになります (キーも
  ⌨ キーも無く、ツールバーのボタンも 🎮 パッドになる)。ひとつのゲームを遊んでもらうサイトの定義向けです。
  振動できる端末では、キーに触れると短く振動します (Android アプリは端末の「タップ時の振動」設定に
  従います。ブラウザは Android の Chrome など Vibration API のあるものだけ)。
  配列はマシン定義の `[machine] keyboard` が指すファイル (`machines/README.md` の「画面キーボード」)。
* **キー入力**: 「文字」はホストのキー配列どおりの文字を送ります (US 配列でも記号がキートップどおり)。
  「位置」は日本語キーボードの配置で対応付けます (ゲーム向き)。日本語配列のホストでは「位置」が既定。
  内蔵のどの機種でも選べます (その機種のキーボードに無い文字、たとえば MZ-700 の `{` や `|` は打てません)。
  書き方は `machines/README.md` の `[chars]` を参照。
* **ゲームパッド**: 接続すると、ジョイスティックのある機種 (PC-8801FH, PC-6001mkII) では
  ジョイスティックとして、無い機種や非対応ソフト向けにはキー割り当て (テンキー / カーソル + スペースなど)
  として使えます。PC-8001・PC-8001mkII・PC-8801FH には、テンキーの 2468 とカーソルキーのほかに、PC-8001 の
  ゲームに多いテンキー 1235 (5 が上、1・2・3 が左・下・右) の割り当てもあります。Windows/macOS は gilrs、Linux は /dev/input/js* を直接読みます。
  ジョイスティックとして使うときは、ボタンを押すか方向を入れたパッドから順に
  ジョイスティック 1、2 に割り当てます (ホスト側の番号には依存しません)。
  「設定 > ゲームパッド」に接続中のパッド名と割り当て先、いま押されている方向・ボタンが表示されます
  (環境変数 `EMU_PAD_LOG=1` で、マシンに送った状態と接続・切断を、`=2` で gilrs が受け取った生の入力も標準エラーに出力)。
  つないだのに反応しないときは「設定 > ゲームパッド > ゲームパッドを探し直す」。それでも反応せず、
  `EMU_PAD_LOG=2` で押しても何も出ない場合は、OS 側 (Windows なら joy.cpl でも反応しない、など) を
  疑ってください (Windows の再起動で直った例があります)。
* **拡張 RAM** (PC-8801FH / PC-8801FH-IPL): 「設定 > 拡張 RAM」で 128KB (1 枚) か 512KB (4 枚) の拡張 RAM
  ボードを取り付けます。ポート E3h の bits 1-0 で 32KB のバンクを、bits 3-2 でカードを選び、ポート E2h の
  bit 0 で読み出しを、bit 4 で書き込みを 0000h〜7FFFh に出します (読み書きは別々なので、ROM を読みながら
  カードに書けます)。E2h を読むと状態が逆の意味 (0 = そちらに行く) で返ります。付けていないカードは
  何もない扱いです。
* **PCG**: 「設定 > PCG」で PCG-8100 / PCG-8800 (PC-8001mkII では PCG-8200) を取り付けます (PC-8001 は PCG-8100 付きが既定)。
  文字パターンの書き換えと 3 和音の発音に対応。
* **PCG-700** (MZ-700): 「設定 > PCG」で HAL 研究所の PCG-700 を取り付けます (既定はなし)。E010h (データ)、
  E011h (アドレス下位)、E012h (bits 2-0 アドレス上位、bit 3 SSW = 1 で ROM 表示、bit 4 WE、bit 5 CG ROM から
  コピー) で、両方の文字セット (アトリビュート bit 7) のコード 80h〜FFh、計 256 文字を書き換えます。WE が 1 の
  あいだは E010h〜E012h への書き込みのたびに書き込まれ、E000h〜FFFFh を DRAM にしているときも反応します
  (DRAM にも書かれる)。電源投入時の中身は CG ROM の写しで、リセットでは消えず、リセット後は SSW = 1 (ROM 表示)。
* **サウンドボード II** (PC-8801FH / PC-8801FH-IPL): 「設定 > サウンドボード II」で PC-8801-23 (YM2608 OPNA、
  ADPCM 用 RAM 256KB) を取り付けます。ポートは A8h (アドレス/ステータス)、A9h (データ)、ACh・ADh (FM 4〜6 と
  ADPCM 側) で、OPNA の 2 組目のレジスタは 1 組目の隣ではありません。間の AAh がボードの割り込みマスクで、
  bit 7 が 1 のあいだ割り込みを止めます (リセット直後はこちら)。読むと bit 7 にその値が、他のビットには 1 が
  返ります。割り込みは OPN と同じサウンド割り込み (レベル 4) です。
  FM 6 チャンネル (レジスタ 29h bit 7 で 4〜6 チャンネルが有効)、左右の定位と LFO、SSG、リズム音源、ADPCM
  (CPU からのメモリ読み書きと再生、EOS・BRDY のフラグと割り込み) に対応。リズム音源の音は YM2608 の中の ROM
  にあるので、ROM フォルダに `ym2608_adpcm_rom.bin` (8KB) か、M88 などと同じ `2608_bd.wav` `2608_sd.wav`
  `2608_top.wav` `2608_hh.wav` `2608_tom.wav` `2608_rim.wav` を置くと鳴ります (無ければリズムだけ無音)。
  PC-8801FA/MA が内蔵する OPNA も同じ部品 (`ym2608`) で、こちらは 44h〜47h の 4 ポートが連続しているので
  そのまま置けます (FH/MH の内蔵音源は OPN なので 44h・45h だけです)。
* **2HD ディスク**: ディスクユニット (`parts/pc80s31.toml`) のドライブは、サブ CPU がポート F4h の bit 0/1 を 1 に
  すると 2HD モードになり、2HD のディスク (D88 のメディア種別 20h) を読み書きします。2D モードのドライブは
  2HD のディスクを、2HD モードのドライブは 2D/2DD のディスクを読めません (アドレスマークなし)。フォーマットすると
  そのときのモードがイメージに記録されます。PC-8801FH・PC-8001 のディスク ROM はポート F4h を使わないので、
  これまでどおり 2D のままです。PC-8801MH/MA のディスク ROM を使えば 2HD が使えるはずです (その ROM での確認はまだ)。

### テープ
| 機種 | 形式 | 仕組み |
|---|---|---|
| PC-8001 / PC-8801 | `.cmt` (生データ), `.t88` | 8251 経由。ポート 30h のモーター/速度設定に従って 600/1200bps で送る。`CSAVE` / `SAVE "CAS:…"` は録音して `.cmt` で保存 |
| MZ-700 / MZ-1500 | `.mzt`, `.mzf`, `.m12` | MZ 形式のパルス列を生成して 8255 PC5 へ。モニタの `L` で読み込み。録音は PC1 に書かれるパルス幅を測って MZF に戻す。モーターはモニタが PC3 (M-ON) のパルスで入り切りし、PC4 で確かめる (読み込みが終わるとテープが止まり、テープ動作中の最高速も終わる) |
| PC-6001 / PC-6001mkII / PC-6601 | `.p6`, `.cas` | サブ CPU がバイト単位で渡す (600/1200bps)。`CLOAD` で読み込み、`CSAVE` で録音 |
| X1 | `.tap` | サンプリングレート (4 バイト) とサンプルごとの 1 ビット (MSB から) の X1 用テープイメージ (「TAPE」ヘッダ付きも可)。サブ CPU のデッキ制御 (再生・停止・早送り・巻き戻し・APSS・録音) に従って 8255 ポート B bit 1 へ。録音はポート C bit 0 の波形を 48kHz で記録 |
| FM-7 | `.t77` | XM7 のテープイメージ (レベルとその長さの組の並び)。FD00h bit 1 でモーターが回っている間 FD02h bit 7 へ。録音は FD00h bit 0 の波形を .t77 に戻す (テープの今の位置から上書き) |
| MSX2 | `.cas` | 1200 ボーの FSK (1200Hz / 2400Hz) を作って PSG ポート A bit 7 へ。BIOS がそのまま読む。録音は PPI ポート C bit 5 の波形から `.cas` に戻す (1200 / 2400 ボーとも) |

#### MZ-1500 のクイックディスク
* 「メディア → クイックディスク」で `.qdf` (クイックディスクの生データ。`-QD format-` で始まる 81,936 バイト) か
  `.mzt` / `.mzf` / `.q20` (テープと同じ 128 バイトのヘッダ + データの並び。1 ファイルを 1 つのファイルとして
  ディスクに並べる) を入れます。電源投入時・リセット時にディスクがあれば先頭のファイルを読んで起動し、
  無ければ「Please push key」のメニュー (Q: クイックディスク, C: テープ, M: モニタ) になります。
  メニューは 1 行ずつキーを確かめるので、キーは少し長めに押してください。
* モニタ 9Z-502M の `QL` (読み込み)・`QS` (セーブ) などがそのまま使えます。書き込んだ内容は読み込んだときの
  形式 (`.qdf` か `.mzt`) で元のファイルに書き戻します。「新しいブランクディスク」は未フォーマットの `.qdf` です。
* ドライブは、前のバイトがプログラムに読まれるとすぐ次を渡し、ブロックの間ではプログラムが次のブロックを
  待ち始めるまで待ちます (実機の回転待ちはありません)。CRC は常に正しいものとして扱います。

#### MZ-1500 のフロッピーディスク (MZ-1E05)
* 「設定 → フロッピーディスクユニット」で MZ-1E05 (2 ドライブ) をつなぎます (既定はなし。変えるとリセット)。
  つなぐと、電源投入時にモニタ 9Z-502M がまずフロッピーから起動しようとし (IPLPRO のディスク)、だめなら
  メニューになります。クイックディスクから自動で起動させたいときは「なし」にしてください。
* ROM ファイルは要りません (起動処理は 9Z-502M にあります)。MZ-1E05 自身の ROM は MZ-700 で使うもので、
  `machines/parts/mz1e05_bios.toml` で F000h に割り付けられるようにしてあります (ファイル名 `mz1e05.rom`、
  無くても動きます。まだどの機種にも入れていません)。
* `.d88` (と生の `.2d`) が使えます。2D (40 シリンダ) / 2DD (80 シリンダ)、両面、256 バイト x 16 セクタ。
  FDC は MB8876 (データバスが反転) で、ディスクにはプログラムから見た値の反転が記録されます。
  サイドの選び方は EmuZ-1500 (CSCP) と同じにしてあるので、そちらで使っていたイメージがそのまま読めるはずです
  (実物から吸い出したイメージとは表裏が逆になる可能性があります。確認できていません)。
* 読み書き・フォーマット (write track) に対応。データは前のバイトがプログラムに渡るまで待つので、
  取りこぼし (lost data) は起きません。

#### MSX2
* スロット構成: 0 = MAIN-ROM、1 = カートリッジ 1、2 = カートリッジ 2、3 は拡張スロット
  (3-0 = メモリマッパー付き RAM、3-1 = SUB-ROM、3-2 = DISK-ROM、3-3 = MSX-MUSIC)。RAM は
  「設定 → メイン RAM」で 64KB / 128KB (既定) / 256KB / 512KB (変えるとリセット)。
* キー: GRAPH = 左 Alt、かな = カタカナ/ひらがなキーか右 Alt、STOP = Pause か F9、SELECT = End か F8、
  HOME/CLS = Home、INS / DEL = Insert / Delete。F12 はリセット。日本語 (JIS) 配列で、
  US 配列のキーボードでは「設定 > キー入力 > 文字」で記号が打てます。
* カートリッジ: 「メディア → Cartridge slot 1 / 2」で `.rom` などを挿し、リセットします (`carta` / `cartb`)。
  64KB までは普通の ROM (先頭の "AB" ヘッダから置き場所を決める)、それより大きいものはメガ ROM として
  バンク切り替えの方式を中身から推定します (ASCII 8KB / ASCII 16KB / コナミ / コナミ SCC。fMSX と同じく、
  バンクレジスタへの書き込み命令の数で決める)。ファイル名に `ASCII16` / `ASCII8` とあればそれに従います
  (推定では 6000h だけで切り替える ROM をコナミと取り違えるため。Nextor の配布 ROM はこの名前)。SCC 音源も鳴ります。
* Nextor: `Nextor-*.StandaloneASCII8.ROM` / `StandaloneASCII16.ROM` をカートリッジに挿すと Nextor が起動し、
  本体のディスク ROM のドライブ (A: / B:) をそのまま使います (Nextor 3.0.1 の両方の ROM で、`CALL FORMAT`・
  SAVE・LOAD と MSX-DOS 2.20 の起動を確認)。DOS として起動するには、ディスクに NEXTOR.SYS (または MSXDOS2.SYS) と
  COMMAND2.COM が要ります
* ディスク: 2DD のドライブが 2 台 (`fdd0` / `fdd1`)。`.dsk` (720KB の 2DD、360KB の 1DD のベタイメージ) と
  `.d88` が使えます。「新しいブランクディスク」は未フォーマットなので、`CALL FORMAT` でフォーマットします。
* MSX-MUSIC: YM2413 (ポート 7Ch・7Dh) は常に載っています。FMBIOS.ROM が無いときは、ゲームが OPLL を探す
  目印 ("APRLOPLL") だけを置いています (`machines/roms/msx2/opll.asm`)。BASIC の `CALL MUSIC` などを使うには
  FMBIOS.ROM が要ります。
* ジョイスティック: 2 ポート。ゲームパッドはそのままジョイスティック (方向 + トリガー A・B) になります。
* 画面: 表示 512 ドット幅 (256 ドットのモードは横 2 倍) に左右 16 ドット、上下は 192 / 212 ラインを
  240 ラインの中央に置きます。VDP は TMS9918A / V9938 / V9958 の 3 種類を部品として持っていて、
  `type = "v9938"` を `tms9918a` にすれば MSX1、`v9958` にすれば MSX2+ の画面になります。

#### PC-6001mkII のディスクと拡張 ROM
* **ディスク**: PC-6031 (1D, 40 トラック x 16 セクタ) をつないだ状態で起動します (「設定 → ディスクユニット」で
  なし / 1 台 / 2 台。変えるとリセット)。起動時に「How Many Files?」が増えます。`.d88` (1D) とベタの 1D イメージ
  (163,840 バイト) が使え、起動ディスクなら電源投入時にそのまま起動します。「新しいブランクディスク」は
  ディスク BASIC 用にフォーマット済みです。1DD (PC-6001mkIISR / PC-6601SR 用) のイメージは読めません。
* **拡張 ROM**: 「メディア → Extension ROM」で ROM イメージ (`.rom` `.bin` など) を挿し、リセットします。
  先頭が `AB` のもの (ゲームや GAME コンパイラ) は自動で起動し、そうでないもの (EXAS コンパイラなど) は
  N60-BASIC から `EXEC &H4000` などで呼びます。
* **戦士のカートリッジ**: 16KB を超えるイメージは、大きさで種類を決めてバンク切り替え式として扱います
  (128KB まで: 戦士のカートリッジ、512KB まで: mkII、それ以上: mkIII)。カートリッジ上の RAM も使えます
  (電源を切ると消えます)。mkII の SCC 音源は未対応です。

#### PC-6001 と PC-6601
* **キー** (PC-6001mkII・SR も同じ): INS = Insert、DEL = Delete、HOME/CLR = Home、PAGE (PC-6001 の ↓↑) = PageDown、
  MODE = PageUp、CAPS = CapsLock、STOP = Pause、GRAPH = Alt、かな = カタカナ/ひらがなキーか右 Alt。
  かなの入力中に SHIFT+PAGE を押すと、ひらがなとカタカナが切り替わります。
* **PC-6001**: 部品は PC-6001mkII の PC-6001 モードと同じです (サブ CPU、画面、PSG)。ただし画面の色は
  MC6847 のもので、テキストは暗い緑の地に明るい緑の文字になります (mkII の互換モードは黒地に白)。RAM は C000h〜FFFFh の
  16KB で、「設定 → RAM」で 32KB (8000h〜BFFFh の拡張 RAM) にできます (変えるとリセット)。互換 BASIC は
  拡張 RAM を画面ページに使うので、32KB にすると「How Many Pages?」に 3・4 と答えられます。タイマー割り込みは
  2ms 固定です。PC-6031 ディスクユニットは「設定 → ディスクユニット」でつなげますが、使うにはディスク対応の
  BASIC が要ります (既定はなし)。
* **PC-6601**: PC-6001mkII と同じメモリ・画面・音声に、内蔵の 3.5 インチドライブ (1D) が付いています。
  ドライブは uPD765A で、データは DMA で 1KB のバッファへ送られ、CPU はポート D0h〜D3h (上位アドレスが
  バッファ内の位置) で読み書きします (PC6001VX と同じ仕様)。ドライブは 2 台分 (2 台目は増設ドライブ)。
  `.d88` (1D) が使え、「新しいブランクディスク」はディスク BASIC 用にフォーマット済みです。起動時にディスクが
  入っていると「How Many Files?」を聞き、起動ディスクならモード 5 でそのまま起動します。外付けの PC-6031 は
  つながっていません。
* **CGROM66.66**: PC-6601 の 40 桁表示 (モード 5 の文字と、それを使うゲームの画面) のフォントです。
  ごかんBASIC には付いていないので、同梱の bdf2cgrom66 で作るか、実機のものを ROM フォルダに置いてください
  (PC-6001mkII の CGROM60m.62 にあたるもの)。無いときは CGROM60.66 の文字で代用するので、文字は出ますが、
  グラフィック文字で描くゲームの画面は崩れます。

**高速読み込み**
* PC-8001 / PC-8801: 「設定 > テープ高速読み込み」(既定: する)。8251 が前のバイトを読み終わるまで
  テープが待つので、データを取りこぼさず読み込みます。次のバイトは前のバイトを読んでから
  1ms 後に届きます (実時間の 600 ボーで約 18ms)。N88-BASIC V1 は 8251 の受信割り込みで
  テープを読むので、割り込み処理が終わる前に次のバイトが届くとスタックが溢れます。この「待つ」仕組みは
  `.cmt` に記録されていないブロック間の空白の代わりにもなっていて、`MON` → `L` で
  機械語とBASICが続けて入ったテープ (自動ロード) も実時間・高速どちらでも読めます。
* 全機種: 「設定 > テープ動作中は最高速」(既定: オン)。テープが動いている間だけ
  速度制限を外します (MZ-700 と PC-6001 はこちらで速くなります)。

録音のしかた (3 機種共通): 「テープ > 録音」(テープが無ければ「新しいテープ (録音)」) を押してから
`CSAVE` / `SAVE "CAS:…"` / モニタやゲームのセーブを実行します。録音したものは、取り出し・別のテープを
入れたとき・機種の切り替え・終了時にファイルへ書き戻します (既存のファイルは最初に `.bak` を作成)。
* デスクトップ版の「新しいテープ (録音)」「新しいブランクディスク」「新しいハードディスク」は、その機種の TAPE / DISK / HDD フォルダに
  `new-日付-時刻.mzt` (機種に合った拡張子) という名前で作られ、書き込みがあると保存されて「最近使ったファイル」に
  入ります。好きな名前にするには「別名で保存」。Web 版は `untitled-…` の名前でブラウザに保存します。
* **ハードディスクを接続したままにする**: 「メディア → ハードディスク n → 📌 接続したままにする」に印を付けると、
  次に起動したときや、ほかの機種から戻したときも、そのイメージをつないだ状態で始まります (Web 版はページを開き直したときも)。
  機種ごと・ドライブごとの設定です。印を付けたまま別のイメージを開くか新しく作ると、そちらが接続したままになり、
  取り出すと印も外れます。印だけを外せば、今回はつないだままで次からは空です。イメージが見つからないときは空のまま起動し、
  設定は残ります (ファイルが戻れば次の起動でまたつながります)。`--insert` で指定したドライブは、その回だけ指定が優先です。
  同じイメージをつないだエミュレータを 2 つ同時に動かすと、あとから保存したほうの内容だけが残ります。
* 録音のあと、停止せずに ▶ (再生) を押すと、いま録音したところの頭から再生します (MZ-700 で
  ゲームのセーブ直後にロードするときなど)。

書き込み禁止 (フロッピー・クイックディスク。X1 のテープは誤消去防止のツメ): 「メディア → ドライブ n →
🔒 書き込み禁止」でいつでも (ディスクを入れたままでも) 切り替えられます。禁止中はメニューとステータスバーの
ファイル名の前に 🔒 が付きます。
* FDC はそれをソフトに伝えます: uPD765 は SENSE DRIVE STATUS の ST3 bit 6 (WP)、MB8877 はタイプ I コマンドの
  ステータス bit 6。書き込み (WRITE DATA / WRITE DELETED DATA / FORMAT、WRITE SECTOR / WRITE TRACK) は
  uPD765 では異常終了 + ST1 の NW、MB8877 では WRITE PROTECT で終わり、イメージは変わりません。
  PC-6031 系 (PC-6001) の書き込みはエラーになります。
* 入れたときの状態: D88 (`.d88` `.d77` など) はヘッダの 1Ah が 10h なら禁止。ヘッダのない形式 (2D・2DD・2HD の
  ベタイメージ、FDI、MSX の `.dsk`) は書き込み可。読み取り専用のファイルは (D88 に何枚入っていても全部)
  禁止で入ります。複数ディスク入りの D88 は 1 枚ごとに状態を持ち、切り替えはいま選んでいるディスクだけ。
* 切り替えはそのときだけのもので、ファイルのヘッダは書き換えません。保存するときも D88 の 1Ah は読んだときの値の
  ままです (配布元が禁止にしたディスクは、一度外して書き込んでも、次に開くとまた禁止で入ります)。
* デスクトップ版は禁止中のディスクをファイルに書き戻しません。禁止にする前の変更は、禁止にしたときに
  保存します (保存できないとき (読み取り専用のファイルなど) は禁止にせず、「別名で保存」を案内します)。

コマンドライン:
```
--insert slot=file             メディアを挿入 (slot: fdd0, fdd1, tape, MSX2 は carta, cartb、FM-7 は cart (ROM カード) も)
--protect slot                 そのスロットに入れたメディアを書き込み禁止にする
--set name=value               スイッチ (DIP スイッチやクロック) の初期値
--scale smooth|sharp|integer   表示の引き伸ばし方
--backend x11|wayland          (Linux) 表示系の指定
```

#### FM-7
* **ブートモード**: 「設定 → ブートモード」で BASIC / DOS (変えるとリセット)。BASIC モードは F-BASIC ROM を
  有効にして boot_bas.rom から、DOS モードは F-BASIC ROM を切って boot_dos.rom から起動します。XM7 の互換 ROM は
  どちらもディスクの 1 セクタ目を読んで (BASIC: 0100h、DOS: 0300h へ) 実行するだけで、ディスクが無いと
  「PLEASE INSERT DISKETTE!!」で待ちます。
* **ディスク**: MB8877 にドライブ 4 台 (`fdd0`〜`fdd3`)。`.d77` / `.d88` (2D) が使えます。
* **FM 音源カード**: 「設定 → FM音源カード (MB22459)」であり / なし (既定はあり、変えるとリセット)。YM2203 を
  FD15h (コマンド)・FD16h (データ)・FD17h (割り込み、bit 3) で動かします。OPN の割り込みはメイン CPU の IRQ に
  つながり、FD02h ではマスクされません (FD03h bit 3)。OPN の I/O ポート A にジョイスティックが 2 本つながり、
  ポート B の上位 4 ビットで選びます (2 = 1 本目、5 = 2 本目)。ホストのゲームパッド 1 / 2 がそれぞれに当たります。
  カードを「なし」にすると FD15h〜FD17h は FFh を返します。
* **Z80 カード**: 「設定 → Z80カード (MB28021)」であり / なし (既定はなし、変えるとリセット)。FD05h の bit 0 に 1 を
  書くとメインの 6809 が止まり、4MHz の Z80 が同じメモリマップ (FD00h〜FDFFh の I/O も含む) で動きます。0 を書くと
  (6809 からでも Z80 からでも) 6809 に戻ります。Z80 は選ばれるたびにリセットされず、止まったところから続けます。
  リセットのあとは 6809 から始まり、Z80 は 0000h から始まります。Z80 の I/O ポートと割り込みはつないでいません
  (IN は FFh)。富士通の CP/M-80 では I/O をすべて 6809 側で行うので、これで足りるはずですが、CP/M-80 では確かめていません。
* **テープ**: `.t77` の再生と録音。F-BASIC の `LOAD` / `SAVE` は、同じハードウェアの FM-7-COMPAT で確かめています
  (XM7 の互換 ROM には F-BASIC がありません)。
* **互換 ROM の制限**: XM7 の互換サブシステム ROM は、行入力のコマンド (GET 04h、GETC 05h など) で入力を待たずに
  すぐ戻ります。サブシステムで行入力をするソフト (たとえば独自 DOS のコマンドプロンプト) は、入力を受け取れず、共有 RAM に
  残ったままの内容を入力として扱ってしまいます。また、YAMAUCHI コマンド (3Fh) でサブシステム ROM の中のルーチンを
  番地指定で呼ぶソフト (たとえば S-OS SWORD の Z80 カード版) は、互換 ROM ではその番地に何もないのでサブ CPU が暴走し、
  BUSY が解けないままメイン側が止まります。どちらも実機のサブシステム ROM (subsys_c.rom) が要ります。
* **キー**: 日本語 (JIS) 配列。GRAPH = Alt、カナ = カタカナ/ひらがなキー、CAP = CapsLock (カナと CAP は押すたびに
  切り替え)、BREAK = Pause、PF1〜PF10 = F1〜F10、EL = End、CLS = PageUp、DUP = PageDown、HOME = Home、
  INS / DEL = Insert / Delete。キーリピートは 700ms のあと 70ms ごとで、SHIFT+CTRL+0 で止め、SHIFT+CTRL+1 で
  戻します (実機と同じ)。F12 はリセット。「設定 > キー入力 > 文字」ではホストの文字をそのまま送ります
  (キーボードが文字コードを送る機種なので `[chars]` は要りません)。

#### X68000・X68000 XVI・X68030
* **必要なもの**: シャープが公開した IPL ROM (X68000 は `IPLROM.DAT`、XVI は `IPLROMXV.DAT`、X68030 は `IPLROM30.DAT`) と、起動するディスク
  (Human68k 3.02 のシステムディスクなど)。どちらも付属しません。ROM はデータ置き場の `X68000/ROM`、XVI は
  `X68000 XVI/ROM`、X68030 は `X68030/ROM` に置きます (ソースから動かすときは、どれも `ROM/X68000` でもかまいません)。
* **フロッピー**: 2HD ドライブ 2 台 (`fdd0`・`fdd1`)。`.xdf`・`.dim`・`.d88` が使えます。
* **ハードディスク (X68000)**: SASI が 4 台 (`hdd0`〜`hdd3`)。`.hdf` (256 バイトブロックのベタ。10 / 20 / 40MB)・`.hdi`・
  `.nhd` が使えます。
* **ハードディスク (XVI・X68030)**: 内蔵 SCSI に 7 台 (`scsi0`〜`scsi6` = SCSI ID 0〜6)。`.hds` (512 バイトブロックのベタ)・`.hdi`・
  `.nhd` が使えます。SCSI ROM (`SCSIINROM.DAT`) が要り、Human68k 3.02 のシステムディスクのイメージから作れます。
  ```
  python tools/make_x68k_scsirom.py HUMAN302.XDF <出力フォルダ>
  ```
  できた `SCSIINROM.DAT` を `IPLROMXV.DAT` (`IPLROM30.DAT`) と同じフォルダに置きます。起動部分はこのエミュレータ独自のもの
  (`tools/x68k_scsirom.s`)、SCSI の IOCS はディスクの FORMAT.X に入っているシャープのものなので、できた ROM は配布しないでください。
  一緒にできる `SCSIEXROM.DAT` は外付けボード (CZ-6BS1) 用で、ボードをまだ作っていないので使いません。
* **新しいハードディスクを使う**: 「メディア」で容量を選んで新しいディスクを作り、システムディスクから起動して `format` を
  実行します。「ハードディスク」の「装置初期化」のあと、「領域確保」で「システム転送」を「する」にすると、
  フロッピーなしでそのハードディスクから起動できます。Human68k は起動時につながっていたハードディスクだけを使うので、
  あとからつないだらリセットしてください。「📌 接続したままにする」なら、次の起動からはじめからつながっています。
* **設定**: メインメモリ (1〜12MB、X68030 は 4〜12MB。変えるとリセット)。XVI は CPU クロック (16MHz / 10MHz)、X68030 は FPU (なし / MC68882) も。
* **X68030**: 起動した直後の CPU のキャッシュは切れています。Human68k の `cache on` で入ります。FPU は、実機の
  出荷時と同じく最初は付いていません (小数の計算は、システムディスクの CONFIG.SYS にある FLOAT2.X が行います)。「設定」で MC68882 を
  付けたら、CONFIG.SYS の `FLOAT2.X` を `FLOAT4.X` に変えると、小数の計算に使われます。CONFIG.SYS の IOCS.X は「バージョン 1.3 以降の ROM での組み込みは
  できません」と断られますが、X68030 の ROM ではそれが正しい動きです。
* **キー**: 日本語 (JIS) 配列で、US 配列のキーボードでは「設定 > キー入力 > 文字」で記号が打てます。XF1〜XF4 = 左 Alt・無変換・変換・
  右 Alt、かな = カタカナ/ひらがなキー、全角 = 半角/全角キー、HELP = ScrollLock、BREAK = Pause、COPY = PrintScreen、
  OPT.1 / OPT.2 = F11 / F12、UNDO = End、CLR = NumLock、ROLL UP / ROLL DOWN = PageUp / PageDown。
  ホストに無いキーは、**右 Ctrl** を押しながら次のキーで打てます (US 配列やノート PC 向け。左 Ctrl はいつもの CTRL、右 Ctrl も
  これ以外のキーとなら CTRL)。

  | 右 Ctrl + | 1〜5 | 6 | 7 | 8 | 9 | 0 | - | = (JIS は ^) | BS | Insert | Delete | / | [ (JIS は @) | ] (JIS は [) |
  |---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
  | X68000 | XF1〜XF5 | かな | ローマ字 | コード入力 | 記号入力 | 登録 | ひらがな | 全角 | BREAK | COPY | CLR | HELP | OPT.1 | OPT.2 |
* **画面キーボード**: 「⌨ キー」で実機と同じ配置の 113 キー (テンキー、BREAK、XF1〜XF5、OPT.1 / OPT.2 も) が出ます。
  かな・CAPS・INS などのランプも点きます。幅の狭い画面 (スマートフォンなど) では 2 ページに分かれ、「テンキーほか」で切り替えます。
  SHIFT・CTRL・OPT.1・OPT.2 は、1 回押すと次のキーまで、2 回で押したままになります (リセットすると離れます)。
* **OPT.1 を押しながら起動**: SWITCH.X で決めた起動装置にかかわらず、標準の順 (フロッピーが先) で起動します。
  XVI と X68030 は CLR を押しながらだと SRAM の初期化になります (確認が出るので Y / N で答えます)。物理キーを押しながら
  リセットするか、「システム → 押しながら」から選びます。
* **起動時の「OPMDRV3.X が登録できませんでした」**: Human68k 3.02 のシステムディスクの CONFIG.SYS が名前を挙げている
  OPMDRV3.X が、そのディスクに入っていないためです。エミュレータの不具合ではありません。
* **C Compiler PRO-68K 2.1 の組み込み**: 組み込みプログラムはボリューム名でディスクを見分けますが、公開されている
  イメージ (XC2101I.LZH など) は名前が違い、「システムディスク No.1ではありません」と断られます。名前を `XC_SYS1` →
  `XCｼｽﾃﾑ#1`、`XC_SYS2` → `XCｼｽﾃﾑ#2`、`XC_LIB` → `XCﾗｲﾌﾞﾗﾘ` (カナは半角) に直したコピーなら、ハードディスクに組み込めます。
* **代替フォント**: 内蔵の CGROM は KH ドットフォント (SIL Open Font License) と美咲ゴシックから
  `tools/make_x68k_cgrom.py` で作ったものです。字形は実機と違います。

### ヘッドレス実行 (テスト・調査用)
```
emu machines/pc8801fh.toml --headless --seconds 10 --type "print 1+2\n" --png shot.png --wav out.wav
    --dump <device>       デバイスの内部状態
    --peek space:addr:len メモリダンプ (16 進)
    --trace-io            I/O アクセスをすべて表示
    --signals pattern     シグナルの値を表示
    --record slot / --save slot=file   テープ録音と保存
    --type の中の ` は 1 秒待ち
    --hold Key@開始:終了   ホストのキーをその時間 (秒) 押し続ける (例: --hold ArrowLeft@15:17)
    --pad 状態@開始:終了   ゲームパッド 1 の状態 (16 進、bit0 上 1 下 2 左 3 右 4〜 ボタン A B …)
```
Z80 には、指定アドレスに最初に来た時点で実行履歴を止める調査用の設定があります
(`trace = true`, `trace_freeze_pc`, `trace_freeze_after`, `trace_len`。`--dump maincpu` で表示)。
`tools/fdc_trace.py` は `--trace-io` のログから FDC のコマンドと結果を復元します。
`tools/d88list.py` は D88 の各トラックのセクタ (C H R N、サイズ、削除マーク、ステータス) を一覧表示します。

### MCP サーバー (AI エージェントから操作)
`emu-mcp` は、エミュレータを MCP (Model Context Protocol) のサーバーにしたものです。標準入出力で
JSON-RPC をやり取りし、画面は持ちません。リポジトリの `.mcp.json` に登録してあるので、このフォルダで
Claude Code を開くと (初回に許可を聞かれます) `cargo run --release -p emu-mcp` で起動します。
最初に `cargo build --release -p emu-mcp` でビルドしておくと、起動がすぐ終わります。

| ツール | 内容 |
|---|---|
| `list_machines` / `start` / `reset` / `info` | 機種の一覧、起動 (スイッチとメディアも指定できる)、リセット (`boot_key` でキーを押しながら)、状態 (時刻・CPU・空間・メディア・スイッチ) |
| `run` | エミュレート時間で指定ミリ秒動かす (呼んでいない間は止まっている) |
| `screenshot` | 画面を PNG で返す (縮小・ファイル保存も可) |
| `audio` | 鳴っている音を WAV に録音し、音量と周波数を数値で返す (下記) |
| `type_text` / `key` / `pad` | 文字の入力 (英数字・記号・かな・グラフィック文字。その機種のキーボードで打てない文字は飛ばして、結果に出す)、キー (同時押し・押しっぱなし)、ゲームパッド |
| `media` | 挿入・取り出し・保存、テープの再生・録音、ブランク、イメージの選択、書き込み禁止 (`protect` / `unprotect`、`list` と `status` に `[protected]`。`insert` は読み取り専用のファイルなら禁止で入れる。`protect: true/false` で指定も可) |
| `set_switch` | 設定のスイッチ |
| `read_memory` / `write_memory` / `io` | メモリのダンプと書き込み、I/O ポートの読み書き |
| `devices` / `query` / `signal` | 部品の内部状態、部品の値、シグナルの値 |
| `debug` / `registers` / `disassemble` / `breakpoint` / `step` | ターゲットのデバッガ (下記) |
| `state` | マシンの状態の保存と読み込み (下記) |

`run`・`type_text`・`key` などに `screenshot: true` を付けると、終わったときの画面も返します。
機種の定義は `./machines` を先に読むので、定義を書き換えたらビルドし直さずに試せます (部品のコードを
変えたときは再ビルドが必要)。ROM はデスクトップ版と同じデータフォルダ (`EMU_DATA_DIR`、`--data`) と、
定義の `rom_dir` (`ROM/<機種>`) から探します。

#### 録音

`audio action=start path=out.wav` から `action=stop` までのあいだに `run`・`step`・`type_text`・`key`・`pad` で
動かしたぶんの音を、48kHz・16 ビット・ステレオの WAV に書き出します。`start` (ツール) の直後に始めれば、
電源投入時の音から入ります。録音は少しずつファイルに書くので長くてもメモリは増えず、録音の有無でマシンの
動きは変わりません。マシンを起動し直すか `reset` で作り直すと、そこで録音は終わります。

エージェントは音を聞けないので、`stop` と `analyze` は内容を数値で返します。長さ、ピーク、一定時間ごとの
音量 (RMS。dBFS で、最大振幅の矩形波が 0、正弦波が -3)、強い周波数 (最大 12 個、音名付き) です。`from`・`to`
(録音の先頭からの秒) で一部だけを、`interval_ms` で音量の間隔を指定できます。`analyze` は録音中のもの、最後の
録音、`path` で渡した 16 ビットの WAV のどれでも読めます。曲が終わったあとも音量が下がらないところを探し、
そこの周波数を見る、という使い方で、鳴り続けている音を見つけられます。

#### デバッガ

GUI 版と同じデバッガ (上記「デバッガ」) を、ツールとして出したものです。`debug action=on` でオンに
なり、`breakpoint action=add` と `step` は自分でオンにします。オンのあいだはブレークポイントと
ステップ実行が効き、オフに戻せば全速力です。

| ツール | 内容 |
|---|---|
| `debug` | `status` (既定) / `on` / `off` / `break` (今すぐ止める) / `resume` / `history` (直前の PC を残す)。各 CPU の現在地とブレークポイントの一覧も返します |
| `registers` | レジスタ (フラグは文字に展開)、スタックの上、PC にある命令。`set` で書き換え。デバッガがオフでも使えます |
| `disassemble` | 逆アセンブル (既定は PC の周り)。`>` が PC、`*` がブレークポイント |
| `breakpoint` | `add` (種類は `exec` / `read` / `write` / `in` / `out`、`length` で範囲、`value` でその値のときだけ、`pass` で何回目から、`once` で一度だけ) / `list` / `remove` / `clear` / `enable` / `disable` |
| `step` | `into` / `over` / `out` / `count` (指定命令数) / `to` (指定アドレスまで)。`max_ms` で待つ上限 |

ブレークポイントに当たると `run` は途中で止まり、何で止まったか、各 CPU がどこにいるかを返します。
止まっている状態で `run`・`step`・`type_text`・`key` を呼ぶと、そのまま動き出します (止まったままでは
何も起きないため、そう断ってから再開します)。サブ CPU を持つマシンでは `cpu` に番号か部品名
(`disk.cpu` など) を渡すと、そのプロセッサ自身のレジスタ・メモリ空間・I/O 空間を見ます。
ブレークポイントはどちらの CPU のものでも効き、当たればマシン全体が止まります。

#### 状態の保存と読み込み

`state` はマシン全体のスナップショット (上記「状態の保存と読み込み」) です。

* `save` — `path` を付けなければメモリ上の名前付きスロット (`slot`、既定 `default`) に入ります。
  「ここまで動かした状態」を取っておいて何度でも戻れるので、試行錯誤の足場になります
  (サーバーを止めると消えます)。`path` を付けるとファイルで、名前だけ渡したときは機種の
  `STATE` フォルダに `.emustate` として入ります。
* `load` — スロットかファイルから戻します。別の機種のものは読み込みません。
* `info` / `list` — 中身 (機種・エミュレート時刻・取った日時・入っていたメディア) と、
  スロットと `STATE` フォルダの一覧。

### テスト
```
cargo test --release
```
ROM がある機種は、起動して BASIC/モニタが出ること、実行中のクロック切替、
宣言的バンク切替も確認します。PC-8801FH-IPL は ROM がなくても、テスト用のディスクを起動して
ディスクユニットのコマンド (読み書き・高速送信・メモリ転送と実行・状態) を確認します。
画面キーボードは、各機種の配列のキーがすべてその機種のキーマップにあることを確認します。
デバッガは、ブレークポイント (実行・読み・書き・I/O)、ステップ実行 (イン・オーバー・アウト)、
逆アセンブル、サブ CPU を持つマシンの複数 CPU を、専用の小さなマシン定義と PC-8801FH-IPL で確認し、
デバッグウィンドウの操作もオフスクリーン描画で確認します。スナップショットは、全機種について
「状態を保存していない部品がないこと」と「保存・読み込みで寸分違わず戻ること」を確認します。
MC6809 は命令ごとの動作・サイクル数・割り込み (NMI / FIRQ / IRQ、CWAI、SYNC) をユニットテストで、
FM-7 は ROM が無くても仮の ROM で各部品 (メモリマップと ROM の切り替え、共有 RAM とハンドシェイク、割り込み、
VRAM のオフセット・マルチページ・パレット、PSG、FM 音源カード (レジスタ・ステータス・割り込み・ジョイスティック)、Z80 カード (切り替えと再開)、FDC まわり、漢字 ROM、BEEP、.t77 の再生と録音、キー入力) を、
XM7 の互換 ROM があれば起動画面とディスクからの起動 (BASIC / DOS) を確認します。
FM-7-COMPAT は内蔵の ROM だけで、起動 (BASIC / DOS、テスト用のブートセクタ、ブート ROM のディスクルーチン) と、メイン側から共有 RAM 経由で
表示サブシステムのコマンドを送った結果 (画面の文字・画素と返り値) を確かめ、漢字 ROM がコード表の並びで読めることと、
F-BASIC の起動・PRINT・USR とカセットへの SAVE / LOAD・データファイル、システムディスクからのディスク BASIC
の起動、ディスクへの SAVE / LOAD・FILES・NAME・KILL、シーケンシャルとランダムのファイル、DSKINI による
フォーマット、DSKI$ / DSKO$ も確認します
(`crates/emu-modules/tests/fm7_compat.rs`)。
PC-9801VM2-COMPAT は内蔵の互換 BIOS で、2HD・1.44MB のテスト用ブートセクタの起動、ディスクが無いときの表示、
ROM BASIC の入口 (E800:0000h / 0002h) に飛んだときの表示、ROM 吸い出しディスクの実行結果を確かめます。MS-DOS のディスク (`DOS5-1.fdi`・`DOS33-1.fdi`・`DOS5WORK.fdi`) が
環境変数 `PC98_DISKS` のフォルダにあれば、起動とコマンド入力も確かめます (無ければ飛ばします)
(`crates/emu-modules/tests/pc98_compat.rs`)。ハードディスクは、新しく作ったディスクへの INT 1Bh の読み書き・センス・
フォーマット・イニシャライズ、DISK_EQUIP、HDD からの起動を確かめ、`PC98_DISKS` に 40MB の HDD イメージ (`DOS5.hdi`・`DOS33.hdi`)
があれば、MS-DOS を HDD から起動してファイルを書き込み、MS-DOS 5 の FORMAT で新しい 20MB のディスクを初期化・領域確保
(システム転送) して、そのディスクだけで MS-DOS が起動することも確かめます (`crates/emu-modules/tests/pc98_hdd.rs`。イメージはメモリに
読むだけで、ファイルは書き換えません)。
PC-9801VM2 の 8087 は、計算・割り込み・保存した状態の続きを仮の ROM で (`crates/emu-modules/tests/pc98.rs`)、命令を `crates/emu-x86` の
ユニットテストで確かめます。
PC-9801BA と PC-9821Ap2 は仮の ROM で、1MB より上のメモリとその窓、ROM と RAM のバンク、A20、CPU だけのリセット、CPU から見た EGC、
64KB を超える DMA、1.44MB のドライブ、ソフトウェア DIP スイッチ、電池で残る設定、IDE の BIOS とディスクの読み書きと割り込み、FPU のエラーの割り込み、256 色の切り替え・窓・プレーンモード・画面、
PC-9801-86 の PCM と割り込み、保存した状態の続きを
確かめます (`crates/emu-modules/tests/pc98_486.rs`)。486 と FPU の命令は `crates/emu-x86` の、ATA のディスクは
`crates/emu-chips` のユニットテストで確かめます。
X68000 は ROM が無くても、仮の IPL ROM でメモリマップ・割り込み・DMA でのフロッピーの読み込み・画面・キーボード・SASI・XVI の SCSI・
X68030 の CPU を確かめます。68030 の命令は `crates/emu-m68k` のユニットテストで確かめます (68000 にもある命令は、68000 のコアと 1 つずつ
突き合わせます)。FPU の計算は、同じ 80 ビットで計算する PC の x87 と、桁数を多く取って求めた正しい値と突き合わせます。シャープの IPL ROM と Human68k 3.02 のシステムディスク (環境変数 `X68K_SYSTEM_DISK`、または `ROM/X68000/HUMAN302.XDF`) が
あれば、コマンドラインまでの起動と、FORMAT.X で新しい SASI / SCSI ディスクを初期化してそこから起動することも確かめます
(無ければ飛ばします。`crates/emu-modules/tests/x68000.rs`)。
ディスクを取り出さずに入れ替えたとき、マシンから一度空に見えることは、uPD765・MB8877・クイックディスクのドライブで確かめます
(`crates/emu-modules/tests/disk_change.rs`)。Human68k が入れ替えに気付くことも、上のシステムディスクがあれば確かめます。
初期設定は、PC-8801FH の各項目がポートの対応するビットに出ること、以前の設定値の引き継ぎ、PC-9801VM2-COMPAT の DIP スイッチが
リセットで効くことを確かめ、N88-BASIC の ROM があればディスクと ROM からの起動の切り替えも確かめます (`crates/emu-modules/tests/setup_switches.rs`)。
電池で保持する記憶は、作り直したマシンに引き継がれることと、初期化で元に戻ることを、互換 BIOS の PC-9801VM2・FM-7-COMPAT の
時計 IC・仮の IPL ROM の X68000 で確かめます。ROM があれば、MSX2 の `SET SCREEN` とシャープの IPL ROM の X68000 でも確かめます
(`crates/emu-modules/tests/battery.rs`)。
MCP サーバーは、一覧に出しているツールがすべて実際に応答すること、およびデバッガとスナップショットの
ツールを、専用の小さなマシン定義の上で確認します。録音は、PC-9801VM2-COMPAT の起動音の長さと周波数で確認します。

### パッケージ
バージョン番号は `Cargo.toml` の `[workspace.package] version` で決まり、パッケージ名にも使われます。
アイコンは `packaging/icons/` にあり、`python tools/make_icons.py` で 32×32 のドット絵から
SVG・PNG・ICO をまとめて作り直します (exe・インストーラー・.deb・Web 版・ウィンドウで共通)。
出力先は `dist/` です。どのパッケージにも ROM は含めません。
* Windows (Inno Setup 7): `pwsh packaging\windows\build.ps1` で `emu-<版>-windows-x64-setup.exe` ができます。
  管理者権限なしでユーザーごとにインストールでき、インストール時に全ユーザー向けも選べます。
  ISCC.exe が見つからないときは `-Iscc <パス>` で指定します。
* Linux (dpkg): `sh packaging/linux/build-deb.sh` で、ビルドした端末のアーキテクチャ用の
  `emu_<版>_<arch>.deb` ができます (amd64 / arm64 など)。
  依存ライブラリのバージョンはビルドした端末に合わせて決まるので、配る先と同じか古い Ubuntu/Debian でビルドします。
  `--no-build` で既存のバイナリを使い、`DEB_MAINTAINER` で Maintainer 欄を変えられます。
* Web: `sh packaging/web/build.sh [--font <フォント>] [--data <ROM フォルダ>] [--site <site.toml>] [--name <アプリ名>] [--zip]` で `dist/web/` ができます
  (上記「Web (ブラウザ)」)。`--zip` を付けると `emu-<版>-web.zip` にもまとめます。
  Windows では Git Bash から実行します。
* Android: `sh packaging/android/build.sh [--font <フォント>] [--data <ROM フォルダ>] [--aab]` で
  `emu-<版>-android.apk` (`--aab` なら `.aab` も) ができます (上記「Android」)。Windows では Git Bash から実行します。

## 未実装・要確認
* コピープロテクト: D88 にはギャップや CRC が記録されていないため、READ DIAGNOSTIC などで生トラックを
  読む場合は M88 と同じ配置 (ギャップ3 = 32 バイト、CRC 位置は 4Eh) と同じステータス (サイズ違いは
  データ CRC エラー) で返す。Newtron はこれで通る。実ディスク固有のギャップ長などを見るプロテクトは未対応
* PC-8801 の I/O マップ (<http://www.maroon.dti.ne.jp/youkan/pc88/iomap.html>) と突き合わせて残っているもの:
  ポート 52h bits 2-0 のボーダーカラー (アナログ時は 54h〜5Bh に bit 7 を立てて書くほう。初代 PC-8801
  以外では黒に固定なので、値を覚えず捨てている)、32h の AVC (画面出力モード)、40h の JOP1 (ジョイスティックの
  コモン出力。こちらは常に押されたトリガーを返す)・CLDS・PSTB、30h bit2 の CDS (テープ書き込み時の
  キャリア。8251 の出力から作っている)、31h bit5 の 25LINE (行数は CRTC のレジスタから決めている)、
  EAh/EBh の漢字 ROM 読み出し開始・終了 (いつでも読めるので無視)。RS-232C の
  同期モード (30h bits 5-4 = 3) は調歩同期として扱う
* PCG-8200/8800 の下半分 (00h〜7Fh) 選択 (ポート 3) のビットの意味は推定
* PCG-700: ポートの意味は youkan 氏の MZ-700 I/O マップ (<http://www.maroon.dti.ne.jp/youkan/mz700/mziomap.html>)、
  CSCP (eMZ-700)、MZ700WIN で突き合わせた (MAME には無い)。確認は ROM 無しのテストと、実機のモニタ 1Z-009A から
  J コマンドで動かした自作プログラム、WESTERN SHOWDOWN (データ → アドレス → WE 1→0 で 400h バイトを書く
  ふつうの使い方) で、ほかのソフトでは未確認。リセット後の SSW (CSCP と同じく
  ROM 表示にした)、電源投入時の RAM の中身、E5h でロックしているときの E010h〜E012h への書き込み (無視している)、
  WE が 1 のまま E010h・E011h を書いたときの動き (そのアドレスに書く。資料の「WE を 1 のままにしない」からの推定) は未確認
* PC-8001mkIISR (`pc8001mk2sr.toml`): ROM が無いまま書いた定義で、実機の ROM・ソフトでは一度も動かしていない。
  ポートの意味は CSCP (ePC-8001mkIISR) と MAME の pc8001 ドライバで突き合わせ、食い違うところ (MAME は SR の
  画面モードが未完成で、2bpp の選択に 31h の別のビットを使っている) は CSCP に従った。V1 / V2 の別は CSCP と
  同じく BASIC モードのスイッチで決め (30h bit 0-1、31h bit 7 で読める)、V2 では 33h が 80h で始まる。
  ウェイトは mkII と同じ (CSCP の V2 モードのウェイトの違いは未実装。テキスト DMA のバス占有は V2 では無し)。
  未実装: 33h / 35h への書き込みで GVRAM のプレーン選択が主 RAM に戻る動作 (CSCP が M88 から引いているもの)、
  アトリビュートモードのグラフィックのリバース、2 台目の OPN (CSCP の PC-8801-11 相当、A4h)
* SHIBA88 のゲームパッドのトリガーは、方向を入れている間だけ効く (ゲーム側のコードが方向の入力が
  無いと OPN ポート B のトリガーを読まずに戻るため。エミュレータは押されたトリガーを返している)
* PC-6001mkII: TALK の文字列解析は VOICEROM.62 のプログラムがそのまま行い、uPD7752 の音声合成は cisc 氏の測定モデルに基づく近似。7752 内蔵の内部句 (`TALK "f40."` 〜 `"f44."`) は、PC6001V/PC6001VX と同じ録音ファイル f40.wav〜f44.wav が ROM フォルダにあれば再生し、無ければ無音。戦士のカートリッジ mkII の SCC 音源、プリンタは未対応。
  サブ CPU (i8049) は ROM が無いため動作を模倣している (PC-6001・PC-6601 も同じ。SUBCPU.60/66 は使わない)
* PC-6601: 内蔵ドライブのモーター・ドライブ選択 (ポート D6h)、書き込み補償 (D8h) は何もしない。DMA は FDC が
  バイトを出すとすぐ転送する (実際の転送時間は再現していない)。外付けドライブ選択 (ポート B1h bit 2) では
  ポート D0h〜D3h が FFh になるだけで、PC-6031 はつながっていない。CPU は 4MHz (PC6001VX と同じ)
* PC-6001mkIISR / PC-6601SR (`pc6001mk2sr.toml`、`pc6601sr.toml`): 部品は `p6sr_memory`、`p6sr_video`、
  `p6_sub` と `pc6031` の `sr = 1`、`p66_disk` の `dd = 1`。動作は PC6001VX の作りに合わせ、MAME と食い違うところ (ポート C1h の意味、テキストと
  ビットマップの切り替えビット、タイマーの周期など) は PC6001VX に従っている。確認は互換 ROM (互換モードの
  N66 BASIC が起動する) でだけで、実機の SYSTEMROM・SR BASIC・SR の画面モードを使うソフトではまだ。OPN は
  PC6001VX と同じ 4MHz。戦士のカートリッジの「6000h〜7FFFh への書き込みをカートリッジにも渡す」動作は SR の定義ではまだしていない
  サブ CPU の SR 専用コマンド (日付 32h はホストの現地時刻、TV 予約 30h/31h は保存と読み出しだけ)、
  6601SR の 80 トラック (1DD) 内蔵ドライブ (`p66_disk` の `dd = 1`)、1DD の新規ディスクも部品にある。
  未実装: 80 桁モードの画素クロック、ビットマップの 204 ライン目以降の表示位置の細部、テレビ・テロッパー
  (TV 予約の内容でテレビを操作すること)
* PC-6001: テキストは MC6847 の色 (暗い緑の地に明るい緑の文字、CSS で橙)。緑は PC6001VX の画面、橙は MAME の
  値に合わせたもので、実機の色合いとの照合はまだ。グラフィックモードの周辺色は画面先頭の属性で決めている (実機は表示中の属性)
* メモリウェイト (machines/README.md「ウェイト」)。PC-8801FH は実機の計測値と照合済み。ほかの機種の値は
  他のエミュレータの実装に合わせたもので、実機で測った数値との照合はまだ:
  * PC-6001mkII: PC6001VX のモデル (ポート F3h の M1 / ROM / RAM ウェイト各 1、表示期間中のアクセスに +1)。
    N60m-BASIC のループで約 3 割遅くなる
  * PC-8801FH: crazyunit 氏の test-prog2 による PC-8801FH 実機の計測値
    (http://www7b.biglobe.ne.jp/~crazyunit/pc88.html) に合わせた。同じ計測を
    crates/emu-modules/tests/pc88_timing.rs で行い、4/8MHz、メモリウェイトの有無、15/24kHz、V1S / V1H の
    全組み合わせで、メモリは 0.2%、表示中の GVRAM は V1H/V2 で 1.5%
    (400 ライン表示では 3%)、V1S で 4% 以内。
    * メインメモリ: 4MHz はウェイトなし (V1S/N は M1 +1)、8MHz は +1。「メモリウェイト」(既定オフ) を選ぶと
      さらに +1 (4MHz では読み出しだけで、M1 +1 は無くなる)。I/O ポートのウェイトは無い (計測はポート 40h)
    * GVRAM: 表示中は 4MHz +2、8MHz +5 (24kHz の 400 ライン表示では +6)。それ以外は 4MHz ではメインメモリと
      同じ、8MHz は +3
    * V1S/N で高速描画 (ポート 40h bit4、N88-BASIC の SCREEN ,1) がオフのとき、GVRAM を選んでいる間は各ラインの
      大半 (15kHz 80.5%、24kHz 86.7%) で、プログラムのあるメインメモリも含めて CPU がバスを使えない。
      BASIC の LINE ,,BF 7 画面が 34 秒 (実機 34 秒)、高速描画で 17.7 秒 (実機 17 秒)。
      高速描画では代わりに、表示中に触った GVRAM の位置に黒い線 (8 ドット) が出る (見た目は近似)
    * テキスト DMA (V1S/N) は転送 1 バイトに 4MHz で 6 クロック (実機の計測と 0.3% 以内)。8MHz の 10.58 は
      CSCP が PC-8801MA2 実機で測った値で、FH での計測値は無い
    * 垂直同期は CRTC に設定された行数・文字の高さ・帰線の行数で決まる。24kHz は 25 行 55.42Hz / 20 行
      56.42Hz、15kHz は 62.42Hz / 61.46Hz (PC-8001 シリーズも同じ)
    V1S/N の 4MHz では Shift を押すとファンクションキー表示の書き換えに 100ms 以上かかり、その間に
    押したキーは取りこぼされる (実機でも同様と思われる)。V1H/V2 の TVRAM での M1 ウェイトは未対応
  * PC-8001 / PC-8001mkII: CSCP のモデル (メモリ読み出し +1)。テキスト DMA は PC-8801FH と同じ値。BASIC のループで約 4 割遅くなる
  * MZ-700 / MZ-1500: CSCP のモデル。表示中に VRAM (MZ-1500 は PCG も) を触ると次の水平帰線まで WAIT。
    E008h bit7 で帰線を読める。E008h bits 1-4 (ジョイスティック) は何もつないでいない 1 を返す
    (MZ700WIN と同じ。0 だと WESTERN SHOWDOWN がジョイスティックありと見て止まる)。ジョイスティックは未対応
* プリンタはどの機種も未対応
* 表示途中のレジスタ変更 (ラスタ単位の効果) が画面に出るのは MSX2 だけ。ほかの機種はフレーム単位で描く
* PC-9801VM2 / PC-9801VM2-COMPAT の画面は、テキスト GDC に 400 より多いラインが設定されると、その高さになる
  (MS-DOS で `30BIOS -L30 -V` を実行すると 640x480、30 行)。フレームの長さも設定に従うので、30 行では毎秒約 47.6 回に
  なる。400 ラインより少ない設定では 640x400 のまま
* PC-9801VM2 (`pc9801vm2.toml`): 確かめた BIOS は PC-9821 (Ap2) から吸い出したもので、VM2 の実機の BIOS では
  動かしていない。V30 で動かすため、386 以降の命令で書かれた起動部分 (ITF: 初期化、メモリカウント、起動音) を
  自作の小さなプログラムに替え、3 モードドライブを「なし」と判定させてある。26K のサウンド BIOS (SOUND.ROM) は
  自作の短いプログラムで初期化と発音を確かめただけ。ハードディスクは PC-9801-55 の
  SCSI だけで、SASI ボードは ROM が無く NEC の BIOS から見えないので付けていない (PC-9801VM2-COMPAT は
  互換 BIOS が SASI を直接動かし、SCSI ボードは無い)。黒い画面のまま進まないゲームが一部にあり、
  互換 BIOS でも同じ。原因は調べていない
* PC-9801VM2 / PC-9801VM2-COMPAT の 8087: 計算は PC-9801BA の FPU と同じもので、8087 だけの違い (無限大の扱い、
  例外、命令の有無) は資料に合わせた。命令の時間は資料の代表値で、メモリとのやり取りにかかる時間は入れていない。
  正規化されていない数 (unnormal) の計算は実機と違う。メモリスイッチを見て 8087 を使うソフトでの確認はまだ
* PC-9801BA (`pc9801ba.toml`): 実機の BA の ROM では動かしていない。二次キャッシュは無い。
  FPU の計算は PC の x87 と突き合わせてあるが、超越関数は最後の 1 ビットが違うことがあり (実機の 486 とは比べて
  いない)、FPU を使うソフトでの確認はまだ。CPU の速度は命令ごとのクロック数の近似で、キャッシュの効きは再現していない。EGC は資料と
  ユニットテストで確かめたもので、使っているソフトでの確認はまだ。Windows 3.1 も試していない
* PC-9821Ap2 (`pc9821ap2.toml`): CPU・EGC については PC-9801BA と同じ。256 色のうち、窓を使う描き方は実機の起動テスト
  と BIOS、ゲームで確かめたが、プレーンモードは公式の資料が無く、他のエミュレータの作者が調べた内容 (MAME など) に
  合わせたもので、使っているソフトでの確認はまだ。PCM は自作のプログラムだけで確かめ、割り込みの細かな条件は
  資料に無いため推定。ハイレゾモードとウィンドウアクセラレータボードは無い
* YM2608: リズム音源の音量・ADPCM の補間は他のエミュレータに合わせた近似。ADPCM の A/D 変換 (録音) と
  D/A 直接出力 (レジスタ 0Eh)、メモリの x1 ビット構成の細かい違いは未対応。サウンドボード II の割り込みは
  レベル 4 と決めている (ジャンパで変えられる実機の設定には未対応)
* PC-8801MH/MA の 2HD: ポート F4h の意味 (bit n = ドライブ n を 2HD に) は資料からの推定で、実機の ROM での
  確認はまだ。2HD のデータ転送速度 (2D の倍) は、転送待ちを再現していないので区別していない
* X1: 画面のレジスタ、CG / PCG のアクセス、サブ CPU のコマンドは技術資料
  (『X1-Techknow』BNN, 1987) に合わせてある。資料にない部分は CSCP と MAME を参考にした。
  サブ CPU (80C49) は ROM が無いため動作を模倣している (タイマー割り込み、
  TV コントロールは記憶するだけ)。画面はフレーム単位で描くので、表示途中のレジスタ変更 (ラスター処理) は
  反映されない。PCG の通常アクセスは資料どおり「その時ビームがいる文字」に対して行う。倍角 (縦) の扱い、
  ブリンクの周期は推定。400 ライン (高解像度) かどうかは 1FD0h のビット 0 ではなく CRTC のフレームの
  ラスター数で決めている (資料にある設定ではどちらでも同じ結果になる)。FDC は 2MHz 駆動なので
  タイプ I のステップレートは 3/6/10/15ms (`clock_mhz = 2`)。FDC の IRQ は資料どおりどこにも
  つないでいない (ステータスをポーリングする)。MB8877 は実物どおり、CPU や DMA が取りに来ない
  (書き込みなら渡してこない) バイトを待たずに LOST DATA にして進み、セクタの終わりで BUSY を落とす
  (書き込みで最初の 1 バイトが 22 バイト時間来なければ何も書かずに終わる)。セクタ長は ID の N の
  下位 2 ビットで決まり (N = 6 なら 512 バイト)、D88 に記録された長さと違えばその後ろは CRC ではない
  ので CRC エラーになる (セクタ長を変えたプロテクト向け)。D88 がセクタに記録した読み取り結果
  (ステータス) も実物どおりに扱う: アドレスマークなし (E0h) のセクタは見えず、ID の CRC エラー (A0h) は
  一致しないまま Record Not Found + CRC エラー、データマークなし (F0h) は Record Not Found、データの
  CRC エラー (B0h) は読めて CRC エラー。Read Address・Read Track もこれに合わせる。デバッガの
  「デバイス」ページ (または `--dump fdc`、`EMU_DEBUG_DEVICE=fdc`) に、FDC が受けた直近 16 個の
  コマンドと、そのときのドライブ・ディスク・シリンダ・レジスタ・結果のステータスが新しい順に出るので、
  ディスクまわりで動かないときの手がかりになる。0FFCh のドライブ選択はモータオンのときだけ有効という
  実機の挙動は再現していない。記録方式と容量は 0FFCh〜0FFFh を**読む**ことで切り替わる
  (0FFC = FM、0FFD = MFM、0FFE = 2HD、0FFF = 2D/2DD) が、2D 以外に対応していないので
  これらの読み出しは無視している。FM 音源ボードの YM2151 は 4MHz、割り込みはつないでいない (CTC は FM ボードの
  もの 1 つ、デイジーチェーンは CTC → キーボードの順)。YM2151 はデータを書いてから 64 クロック (16µs)
  ステータスの bit 7 (BUSY) を立てる (ymfm と同じ)。BUSY 中に書いたときに実機で起きる書き込みの取りこぼしは
  再現していない。VRAM アクセスのウェイト (実機では表示期間中に入る) は未実装。内蔵フォントの 80h〜9Fh・E0h〜FFh の記号は
  PC-8801 の形 (X1 の CG ROM とは違う)。漢字 ROM はポート 0E80h〜0E82h から読めるだけで、X1 本体の画面には
  漢字を出さない (X1turbo の機能)。2DD のディスクは未対応
* X1turbo: `machines/x1turbo.toml` は turbo の IPL (IPLROM.X1T) 無しで、X1 の互換 IPL で確かめている
  (turbo の IPL の起動画面、DIP スイッチによる起動ドライブの選択は未確認)。turbo III (2HD ドライブ、
  第 2 水準漢字) と turbo Z / Z II / Z III の定義はまだ無い。turbo の部品と設定の対応:
  * Z80 DMA (1F80h): `z80dma`。FDC の DRQ を `rdy` に、`space` / `iospace` に CPU の空間をつなぐ
    (MAME は DRQ を反転して RDY につないでいる)。
  * Z80 SIO (1F90h〜1F93h): `z80sio`。A データ・A 制御・B データ・B 制御の順 (MAME・CSCP と同じ)。チャンネル A が
    RS-232C。チャンネル B のマウスは未対応。外部クロック (ST2 / RT) は無く、A はいつも CTC で動く。
    手元に turbo の通信ソフトが無く、実際のソフトでは未確認。
  * 本体の CTC (1FA0h): `z80ctc` をもう 1 つ。
  * 割り込みの優先順位は資料どおり I/O スロット (FM 音源ボードの CTC) → SIO → DMA →
    本体の CTC → キー入力の順 (デイジーチェーンの並び)。本体 CTC はチャンネル 0 の出力が
    チャンネル 3 に入る配線まで再現しているが、チャンネル 1・2 には 2MHz のクロックが入り、
    その出力が SIO の A・B のクロックになる。
  * 画面の turbo 機能: `x1_video` の `turbo = true`。漢字 VRAM (3800h)、高解像度 (400 ライン)、
    16 ラスター文字と 8x16 フォント、グラフィック 2 ページ、高速 PCG モード、KSEN (下線)、
    ブラッククリップ (1FE0h) を扱う。高速アクセスモードでは、資料どおり各テキスト V-RAM の
    最後のバイト (37FFh / 3FFFh / 27FFh) が対象の文字とフォントを決め、ポートの下位 4 ビットが
    行を指す。PCG 外字 (8x16) は偶数コードが上半分・奇数コードが下半分で、
    1 行あたりのラスター数 (8 / 16 / 32) に応じて 8 ラスターの文字は縦に引き伸ばされる。
  * キーボード: `x1_sub` の `turbo = true` と `mode_b` (定義では設定の「キーボードのモード」)。
    B モードではゲームキー (E3h) が読め、カナが 50 音配列になる。PageUp / PageDown / 変換キーが
    ROLL UP / ROLL DOWN / XFER、ScrollLock か F8 が HELP、PrintScreen が COPY (X1 でも同じ)。
    SHIFT+Home は CLR、SHIFT+Delete は INS。
  * turbo Z の機能: `x1_video` の `z = true`。4096 色のアナログパレット、テキストパレット。
  * EMM (0D00h〜0D03h): `x1_emm`。
  * バンクメモリ (0B00h): 部品は作らず、定義のラッチとメモリマップの規則で書く
    (bit 4 = 0 のとき、bits 3-0 番の 64KB バンクが 0000h〜FFFFh に出る)。
  * DIP スイッチ (1FF0h): `[[switch]]` と `[[io]]` の読み出し式で書く。

  画面とキーボードの turbo の機能は CSCP (eX1turbo) の作りに合わせている。
  * 高解像度: CRTC の 1 フレームが 400 ラスターを超えると 400 ラインで描く。
  * 2 ページの交互表示: 1FD0h bit 1 が 0 のとき、偶数ラスターを 1 ページ目、奇数ラスターを 2 ページ目から出す。
  * 漢字 VRAM のコードは turbo の規則で JIS に直す。
  * 高速 PCG モード: 文字はテキストの 7FFh / 3FFh / 5FFh / 1FFh から、ラインはポートのアドレスから取り、
    CPU は帰線期間まで待つ。

  turbo Z のアナログパレットで 8 色モードの色を表の G*F00h+R*0F0h+B*00Fh 番から取るのは推定。

  ソフトでの確認は L-os Angeles と『イースII』(「謝辞」) くらいで、turbo の機能を広く使うソフトでの確認はまだ。
  2HD の D88 はセクタ単位では読み書きできるが、転送速度の違いは再現していない。
  未実装:
  * Z の 64 色・4096 色の表示モード、スクロール・モザイクなど (1FC1h〜1FC4h)
  * SASI・8 インチ FDD
  * VRAM アクセスのウェイト
* MSX2: VDP のインターレース (424 ライン) と偶数/奇数ページの交互表示、表示位置の調整 (R18)、ライトペン・
  マウスは未対応。VDP コマンドは一度に実行し、CE (実行中) だけ実機に近い時間立てている。
  YM2413 は振る舞いを似せたモデルで、音色はよく使われる ROM のダンプの値。メガ ROM の方式は推定なので、
  外れるもの (SRAM 付きの ASCII、R-TYPE、ゲームマスター 2 など、ほかの方式) は動かない。
  PAL (50Hz) の機種は定義していない
* FM-7-COMPAT (`fm7_compat.toml`): カセットのファイルは同時に 1 つ、
  プリンタ無し。ディスク BASIC は本物の F-BASIC で作ったディスクとの
  読み書きを確かめていない。カセットの記録形式は公開されているテープ形式に合わせ、本物の F-BASIC のテープは
  富士通のデモテープ (.t77) で読めることを確かめたが、SAVE したテープを実機が読めるかは未確認。互換 F-BASIC は
  FIRQ を止めて動くので、FIRQ を横取りするマシン語 (デモテープの SUB の音楽とパレットの動き) は動かない。
  プログラムの中の数値は DumpListEditor の出力と同じ形で持つが、本物の F-BASIC で
  打ち込んだテキストとバイト単位で突き合わせてはいない (行番号の後の空白は持たない)。表示サブシステム ROM は資料から
  書いたもので、実機の ROM の画面と点の単位で突き合わせたのは LINE・CIRCLE・PAINT だけ (細かい動き、
  カーソルの形、文字の字形は違う)。
  FM-7 にないコマンド (FM77AV の拡張など) はエラー 46h。
* FM-7 (`fm7.toml`): 手元に富士通の ROM が無く、実機の F-BASIC・サブシステム ROM では動かしていない。XM7 の互換 ROM
  (ディスク起動だけで F-BASIC を含まない) と、FM-7-COMPAT の内蔵 ROM で確かめている。I/O の意味は XM7 と MAME の
  fm7 ドライバで突き合わせた。
  メインとサブは 10µs ごとに交互に動かし、ハンドシェイクのポート (FD05h、D404h、D40Ah) を触ったところで
  相手に番を譲る。未実装: サブ CPU が VRAM を触っている間の表示の乱れ (D409h はフラグを持つだけ)、プリンタと
  電波新聞社ジョイスティック (FD02h の下位 7 ビットは 7Fh 固定)、低速モード (FD00h bit 0 は常に 2MHz)、
  FM-7 より後の機種の機能 (FM77 の MMR・400 ライン、FM77AV のアナログパレット・ALU・サブシステムの切り替えなど)。
  Z80 カードは XM7・MAME に無いので、Common Source Code Project for FM-7 の動き (FD05h bit 0、4MHz、メモリマップは
  6809 と同じ、選び直しても再開) に合わせた。Z80 の割り込み (そちらでは DIP スイッチで IRQ / FIRQ / NMI をつなげる) は未実装。
  D40Dh の INS LED はシグナル `ins_led` に出すだけで画面には表示しない。サブ側の D410h〜D7FFh は D400h〜D40Fh の
  ミラー (D500h〜D7FFh がワーク RAM になるのは FM77AV から)。パレット (FD38h〜FD3Fh) は下位 4 ビットを持ち、
  F0h と合わせて読み返す。FDC のドライブレジスタ (FD1Dh) は bit 7 (モーター) と bit 1〜0 (ドライブ) を読み返し、
  bit 5〜2 は 1。FD00h〜FD3Fh のうち上に挙げていないポートは FFh を返す。
  CTRL を押したときのキーコードは XM7・MAME と同じ (CTRL+- が 1Eh、CTRL+^ が 1Ch)。FM77AV の資料には
  CTRL+^ が 1Eh、CTRL+¥ が 1Ch のものもあり、実機では未確認
* X68000 / X68000 XVI (`x68000.toml`・`x68000xvi.toml`): 確かめたのは Human68k 3.02 とその付属コマンド、SX-Window 3.1、
  C Compiler PRO-68K 2.1 の組み込みと、ゲームは『アンビバレンツ』くらい。
  画面はフレームの表示期間の終わりにまとめて描くので、ラスタ単位の効果 (表示中のスクロールやパレットの変更) は出ない。
  未実装: ジョイスティック (ポートは
  何も押していない値を返す)、XF5 キー (割り当てたメニューキーをツールバーの操作に使うため押せない)、プリンタ、RS-232C の DSR と CI、拡張スロットのボード (外付け SCSI の CZ-6BS1 など)、FPU、
  スーパーバイザ領域の保護 (E86001h)。ほかの機種 (SUPER、Compact など) は定義していない
* X68030 (`x68030.toml`): 確かめたのは Human68k 3.02 とその付属コマンド、SX-Window 3.1 で、ゲームは試していない。
  68030 の時間は命令ごとの目安にキャッシュとバスの待ちを足した近似で、メモリ・ROM・VRAM の速さは推定。実機とは比べていない。
  FPU (MC68882) は、四則・平方根・剰余と形式の変換は 1 ビットまで正しい値で、超越関数は正しい値を丸めるので、最後の数ビットが
  実機と違うことがある。FPU の時間も目安。24 ビットを超えるアドレス (ハイメモリ) は無い。
  X68000 と共通の未実装は上のとおり
* WSL の Wayland では、WSLg のセッションが別の Linux ユーザーのものだと接続を切られる
  (このとき `--backend x11` で動作)

## ライセンス
emu は [MIT ライセンス](LICENSE) です。著作権表示とライセンス文を残せば、利用・改変・再配布 (商用も) は自由です。無保証です。

* **ROM・ディスク・テープのイメージは含みません。** メーカーの ROM や市販ソフトの権利はそれぞれの権利者にあり、
  このライセンスは及びません。
* **他の人が作った部分**は、それぞれの条件のままです。一覧とライセンス文は
  [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) にあり、「このソフトについて」でも読めます。
  * X68000 の代わりのフォント (`machines/roms/x68000/cgrom.rom`) は KH ドットフォントの改変版で、
    SIL Open Font License 1.1 です。フォント単体での販売はできません。
  * uPD7752 の音声合成の表は cisc 氏の d7752.c、YM2151 の表などは ymfm、PC-6001 系のメモリ配置の一部は MAME によります。
* ほかのエミュレータ (CSCP、M88、PC6001VX、XM7、MAME、Neko Project II など) は、資料にない動作を知るために
  参考にしました。コードはこのエミュレータのために書いたものです。
* 依存クレートを変えたときは `python tools/make_notices.py` で THIRD-PARTY-NOTICES.txt を作り直します
  (`--check` で不足の有無だけを調べます)。

## 謝辞
* [LSX-Dodgers](https://github.com/tablacus/LSX-Dodgers) の作者 [@tablacus](https://github.com/tablacus) さんから、
  PC-8801FH の V2 モードで起動しないことと、X1 では起動するものの DMA 周りの不具合で `TYPE` の内容が
  正しく表示されないことをご指摘いただきました。おかげで次の 2 つを直せました。ありがとうございます。
  * Z80 DMA の読み出しレジスタ (RR1/RR2) が返すバイトカウンタが 1 多かった。実機は転送したバイト数より
    1 少ない値 (= ブロック長) を残す (『X1-Techknow』表 6-8)。LSX-Dodgers はこの値から次のセクタの
    転送先を決めるので、セクタごとに 1 バイトずつ後ろにずれ、ファイルの中身に余計なバイトが混ざっていた
  * PC-8801FH のテキスト DMA が、転送元をポート 32h の bit 4 に従って選んでいた。このビットが変えるのは
    CPU から F000h〜FFFFh に何が見えるか (テキスト V-RAM かメインメモリか) だけで、V1H/V2 の画面は
    いつでも高速テキスト V-RAM から出る。LSX-Dodgers は画面を書くたびにこのビットを倒すため、
    そのあいだ画面に Z80 のコードが表示されていた (V1S/N ではテキストもメインメモリなので、
    こちらは BASIC モードで分けている)
* [@YATYATYAT1122](https://x.com/YATYATYAT1122) さんから、X1turbo で『イースII』が起動せず、FDC のステータス
  (ポート 0FF8h) がビジーのまま戻らないこと、それが直ったあともゲームディスクを認識しないこと、FM 音源の音が
  消えずに鳴り続けることがあることをご指摘いただき、デバッガの画面での調査にも付き合っていただきました。
  おかげで次の 4 つを直せ、ゲームが最後まで遊べるようになりました。ありがとうございます。
  * Z80 DMA の Force Ready (B3h) が、リセットするまで解けなかった。実物は LOAD (CFh) でも解ける。
    『イースII』は Force Ready で一度転送したあと、リセットせずに FDC からの転送を設定するので、DMA が
    DRQ を待たずにブロックを一気に読み終え、セクタの大半を取りこぼしていた
  * MB8877 が、CPU や DMA が取りに来ない (書き込みなら渡してこない) バイトを、いつまでも待っていた。実物は待たずに
    LOST DATA にしてセクタの終わりまで進み、BUSY を落とす。セクタの途中で読むのをやめて BUSY が落ちるのを
    待つプログラムや、転送数をセクタより少なくした DMA が、ここで止まっていた
  * MB8877 が、セクタ長を D88 に記録された長さで扱っていた。実物は ID の N の下位 2 ビットで決める (N = 6 なら
    512 バイト) ので、セクタ長を変えたプロテクトでは読む量も、その後の CRC エラーも違っていた
  * OPN / OPM のエンベロープが、レート 62 と 63 で進まなかった。RR = 15 のリリースは必ずこのレートになるので、
    キーオフしたときの音量のまま音が鳴り続けていた
* [@yone](https://x.com/yone) さんに [RetroPC News](https://retropcnews.com/archives/11732) で紹介していただいた
  おかげで、多くの方に知っていただけました。ありがとうございます。
