# マシン定義ファイル (TOML) リファレンス

マシンは「部品(デバイス)」と「配線」をこのファイルに書くだけで組み立てます。
Rust のビルドが必要なのは、**新しい種類のチップ**を追加するときだけです。
ポート配置・バンク切り替え・クロック・割り込み・DIP スイッチ・画面の重ね合わせ・
パレット・キー配列はすべてデータです。

| ファイル | 内容 |
|---|---|
| `pc8801fh.toml` | NEC PC-8801FH |
| `pc8801fh_ipl.toml` | PC-8801FH-IPL (同じハードウェアに内蔵の互換 ROM `roms/` を載せたもの) |
| `pc8001.toml` | NEC PC-8001 (32KB + 6000h〜7FFFh RAM、PC-80S31、PCG-8100) |
| `pc8001mk2.toml` | NEC PC-8001mkII |
| `pc8001mk2sr.toml` | NEC PC-8001mkIISR (GVRAM 3 プレーンと ALU、パレット、SR の画面モード、OPN。ROM での確認はまだ) |
| `mz700.toml` | Sharp MZ-700 |
| `mz1500.toml` | Sharp MZ-1500 (PCG、SN76489 x2、クイックディスク、MZ-1E05 フロッピー (スイッチ)。キー配列は MZ-700 のもの) |
| `pc6001.toml` | NEC PC-6001 (RAM 16KB / 32KB をスイッチで) |
| `pc6001mk2.toml` | NEC PC-6001mkII |
| `pc6601.toml` | NEC PC-6601 (PC-6001mkII + 内蔵 3.5 インチドライブ) |
| `pc6001mk2sr.toml` | NEC PC-6001mkIISR (OPN、SR の画面・メモリ・割り込み、PC-6031SR) |
| `pc6601sr.toml` | NEC PC-6601SR (PC-6001mkIISR + 内蔵 3.5 インチ 1DD ドライブ) |
| `pc9801vm2.toml` | NEC PC-9801VM2 (V30、640KB、16 色ボード・PC-9801-26K・I/O バンクメモリをスイッチで。PC-9821 から吸い出した BIOS を V30 向けに直した ROM で、N88-BASIC(86)・MS-DOS・ゲームの起動を確認) |
| `pc9801ba.toml` | NEC PC-9801BA (486DX2 40MHz、640KB + 1〜14MB をスイッチで、EGC、IDE ハードディスク `ide0`、PC-9801-26K・PC-9801-55。PC-9821Ap2 から吸い出した BIOS.ROM・ITF.ROM・IDE.ROM で確認) |
| `pc9821ap2.toml` | NEC PC-9821Ap2 (486DX2 66MHz、640KB + 1〜14MB をスイッチで、EGC、256 色の PEGC、PC-9801-86 相当のサウンド、IDE ハードディスク `ide0`、PC-9801-55。実機から吸い出した BIOS.ROM・ITF.ROM・IDE.ROM で確認) |
| `pc9801vm2_compat.toml` | PC-9801VM2-COMPAT (同じハードウェアに内蔵の互換 BIOS `roms/pc98/bios.asm` と FONT.ROM。E8000h には ROM BASIC が無いことを示す入口だけ (`roms/pc98/basic.asm`)。NEC の ROM なしでフロッピーと SASI ハードディスクから起動 (INT 1Bh のハードディスクの呼び出しも BIOS が持つ)。ハードウェアは `parts/pc9801vm2_hw.toml` を include)。実機の ROM を吸い出す 1.44MB の起動ディスク (`roms/pc98/romdump.asm`) は `cargo run -p emu-modules --bin pc98_romdisk -- FILE.IMG` で作る |
| `x1.toml` | Sharp X1 (CZ-800C 相当。FM 音源ボード CZ-8BS1 をスイッチで) |
| `x1turbo.toml` | Sharp X1turbo (漢字 VRAM、400 ライン、グラフィック 2 ページ、高速 PCG、Z80 DMA・SIO・CTC。turbo II も同じ) |
| `msx2.toml` | MSX2 (日本語版。V9938、PSG + OPLL、カートリッジスロット x2、2DD x2、データレコーダ) |
| `fm7.toml` | Fujitsu FM-7 (MC6809 x2、PSG、2D x4、カセット、漢字 ROM、ROM カードスロット。FM 音源カード MB22459・Z80 カード MB28021 をスイッチで) |
| `fm7_compat.toml` | Fujitsu FM-7 に内蔵の互換 ROM (ブート ROM・表示サブシステム ROM・F-BASIC 互換 ROM・漢字 ROM、`roms/fm7/`) を載せたもの。ハードウェアは `fm7.toml` を include。ディスク BASIC (`roms/fm7/fbdisk.asm`) はシステムディスク (`cargo run -p emu-modules --bin fm7_sysdisk -- FILE.d77` で作る) から読み込まれる。内蔵の ROM は `cargo run -p emu-modules --bin fm7_roms -- FOLDER` で FM-7 と同じ名前の ROM ファイルとして書き出せる |
| `x68000.toml` | Sharp X68000 (初代 CZ-600C。MC68000 10MHz、RAM 1〜12MB をスイッチで、2HD x2、OPM + ADPCM、マウス。SHARP が公開した IPLROM.DAT で Human68k 3.02 のシステムディスクがコマンドラインまで起動する。CGROM.DAT が無ければ同梱のフォント `roms/x68000/cgrom.rom` を使う。SASI ハードディスク 4 台 (`hdd0`〜`hdd3`: ID 0・1 の LUN 0・1。HDF = 256 バイトブロックのベタ、10 / 20 / 40MB) から起動でき、Human68k の FORMAT.X で初期化できる。SCSI・FPU・拡張ボードは無し) |
| `x68000xvi.toml` | Sharp X68000 XVI (CZ-634C。MC68000 16.7MHz / 10MHz をスイッチで、RAM 2MB (12MB まで)、XVI の IPL ROM `IPLROMXV.DAT`。内蔵 SCSI (MB89352 `mb89352`、ハードディスクは `scsi0`〜`scsi6` = SCSI ID 0〜6、HDS = 512 バイトブロックのベタ) は SCSI ROM `SCSIINROM.DAT` があるときに使え、FORMAT.X で初期化した SCSI ディスクから起動する。SCSI ROM は `tools/make_x68k_scsirom.py` が Human68k 3.02 のシステムディスクから作る (起動部分はこのエミュレータ独自の `tools/x68k_scsirom.s`、IOCS は FORMAT.X が持つ SHARP の _SCSIDRV をユーザーのディスクから取り出す。外付けボード用の SCSIEXROM.DAT も作るが、ボード CZ-6BS1 はまだ無い)) |
| `x68030.toml` | Sharp X68030 (CZ-500C。MC68EC030 25MHz (`mc68030`)、FPU はスイッチで MC68882 か無し、RAM 4MB (12MB まで)、X68030 の IPL ROM `IPLROM30.DAT`。内蔵 SCSI と SCSI ROM は `x68000xvi.toml` と同じ。SCSI ROM が無いと IPL が止まるので、代わりに中身の無い ROM `roms/x68000/noscsi.rom` を置く。メモリ・ROM・VRAM の速さ (`areas`) は推定) |
| `parts/x68000_hw.toml` | X68000 のハードウェア一式 (サブアセンブリ。`x68000.toml`・`x68000xvi.toml`・`x68030.toml` で共用。CPU・IPL ROM・メモリのスイッチ `ram_mb`・E8E00Bh の値 `mpu_id`・E96000h のハードディスクポート (信号 `hdd_int`・`hdd_drq`) は読み込む側が決める) |
| `parts/x68000_cpu.toml`・`parts/x68000_scsi.toml` | X68000 の MC68000 (`x68000.toml`・`x68000xvi.toml`) と、内蔵 SCSI (`x68000xvi.toml`・`x68030.toml`) |
| `parts/pc80s31.toml` | PC-80S31 ディスクユニット (サブアセンブリ。PC-8001・PC-8001mkII・PC-8801FH で共用。ポート F4h で 2HD モード) |
| `parts/pcg.toml` | ハル研究所 PCG-8100 / 8200 / 8800 (サブアセンブリ) |
| `parts/sound_board2.toml` | PC-8801-23 サウンドボード II (YM2608 OPNA、A8h〜ABh、ADPCM RAM 256KB。サブアセンブリ。PC-8801FH で使用) |
| `parts/pc9801vm2_hw.toml` | PC-9801VM2 のハードウェア一式 (BIOS と FONT の領域とハードディスクインターフェイスは読み込む側が決める: `pc9801vm2.toml` は SCSI、`pc9801vm2_compat.toml` は SASI `pc98_sasi` (スイッチ `hdd_board` で外せる)。`pc9801vm2.toml`・`pc9801vm2_compat.toml` が使う) |
| `parts/pc98_common.toml` | PC-98 に共通のハードウェア (割り込み、DMA、タイマ、キーボード、画面、フロッピー、RS-232C、マウス、26K ほか)。CPU・メモリマップ・タイマのクロックは読み込む側が決める |
| `parts/pc9801vm2_cpu.toml` | PC-9801VM2 の V30 とクロック、メモリ、8087 (スイッチ `fpu`) (`parts/pc9801vm2_hw.toml` が使う) |
| `parts/pc98_486_hw.toml` | 486 の PC-98 のハードウェア一式 (`pc98_common.toml` に、1MB より上のメモリと窓、バンク、A20、EGC、IDE、ソフトウェア DIP スイッチほかを足したもの。CPU のクロックと ROM の領域は読み込む側が決める) |
| `parts/pc9821_hw.toml` | PC-9821A シリーズのハードウェア一式 (`pc98_486_hw.toml` に、PEGC と、4GB の終わりの 1MB を足し、PC-9801-26K を `pc9801_86.toml` に替えたもの) |
| `parts/pc9801_26k.toml` | PC-9801-26K サウンドボード (YM2203、188h / 18Ah、任意の SOUND.ROM を CC000h に。サブアセンブリ) |
| `parts/pc9801_86.toml` | PC-9801-86 サウンドボード (YM2608 と PCM。188h〜18Eh、A460h〜A46Ch・A66Eh、任意の SOUND.ROM を CC000h に。接続は `pc9801_26k.toml` と同じ。サブアセンブリ) |
| `parts/pc9801_55.toml` | PC-9801-55 SCSI インターフェイス (WD33C93 `pc98_scsi`、CC0h / CC2h / CC4h、ハードディスク `scsi0`〜`scsi3`、任意の SCSI.ROM を DC000h に。サブアセンブリ。`pc9801vm2.toml` が使う) |
| `parts/pc98_iobank.toml` | PC-9801 の I/O バンクメモリ (I-O DATA 方式の EMS、ポート ECh、80000h〜9FFFFh に 128KB バンク。サブアセンブリ) |
| `parts/mz1e05.toml` | シャープ MZ-1E05 フロッピーディスクユニット (MB8876 + 2 ドライブ。サブアセンブリ。MZ-1500 で使用) |
| `parts/mz1e05_bios.toml` | MZ-1E05 の ROM (MZ-700 用。F000h に割り付け。ファイルは無くても可) |
| `pc88_keymap.toml`, `pc8001_keymap.toml`, `mz700_keymap.toml`, `p6_keymap.toml`, `msx_keymap.toml`, `x1_keymap.toml`, `pc98_keymap.toml`, `x68000_keymap.toml` | キー配列 |
| `pc88_keyboard.toml`, `pc98_keyboard.toml`, `pc98vf_keyboard.toml` (vf･1〜vf･5 のある PC-9801RA 以降: PC-9801BA・PC-9821Ap2), `pc8001_keyboard.toml`, `pc8001mk2_keyboard.toml` (mkII・mkIISR), `pc6001_keyboard.toml`, `p6_keyboard.toml` (PC-6001mkII・PC-6601・SR), `mz700_keyboard.toml` (MZ-1500 も), `x1_keyboard.toml`, `x1turbo_keyboard.toml`, `msx_keyboard.toml`, `fm7_keyboard.toml`, `x68000_keyboard.toml` | 画面キーボード (実機の写真や図に合わせた配置と刻印) |
| `generic_keyboard.toml` | 画面キーボードを持たない定義に出す、日本語 106/109 キーの配列 |

```
emu pc8801fh                               # 内蔵の定義で GUI 起動 (名前は pc8801fh / PC-8801FH どちらでも)
emu machines/pc8801fh.toml                 # 定義ファイルを指定して起動
emu pc8801fh --fd0 game.d88                # ディスク挿入 (ウィンドウへのドロップでも可)
emu pc8801fh --set clock8m=0               # スイッチを指定して起動
```

これらのファイルは実行ファイルに内蔵されています。設定フォルダの `machines/`
(Windows: `%APPDATA%\emu\machines`, Linux: `~/.config/emu/machines`) に同じ名前のファイルを
置くとそちらが優先され、新しい定義を置けば「ファイル > マシン」に並びます。

## ROM とユーザーデータの置き場所

ROM・ディスク・テープはプログラムとは別の場所に、マシンごとにまとめます。

```
<データ置き場>/<[machine] name>/ROM    ROM ファイル (ファイル名の大文字小文字は区別しない)
                               /DISK   ディスクイメージ (ダイアログの初期フォルダ)
                               /TAPE   テープイメージ
                               /SLOT   カートリッジなど
```

| OS | データ置き場 | 設定 |
|---|---|---|
| Windows | `ドキュメント\emu` | `%APPDATA%\emu` |
| Linux | `$XDG_DATA_HOME/emu` (`~/.local/share/emu`) | `$XDG_CONFIG_HOME/emu` (`~/.config/emu`) |
| macOS | `~/Library/Application Support/emu` | 同左 |

環境変数 `EMU_DATA_DIR` / `EMU_CONFIG_DIR` で変更できます (USB メモリでの持ち運びなど)。
フォルダは機種を初めて起動したときに作られ、ROM が無いとその場所を案内します。
ROM はまずここを探し、無ければ定義ファイルの `rom_dir` (定義ファイルからの相対) を探します。

## 基本概念: シグナル

すべての配線は **シグナル** (名前付きの `u32` 値) です。割り込み線、ラッチ、DIP スイッチ、
8255 のポート出力、式から計算される値が全部同じ仕組みです。シグナルが変化すると、
それに依存するもの (デバイス入力、派生シグナル、メモリマップ規則、クロック) だけが
再評価されます。

### 式

| 書き方 | 意味 |
|---|---|
| `port31` | シグナルの値 |
| `port31[2]` | ビット 2 |
| `port32[1:0]` | ビット 1〜0 |
| `a ? b : c`, `&& \|\| !` | 条件 |
| `+ - * / % & \| ^ ~ << >>`, `== != < <= > >=` | C と同じ演算子・優先順位 |
| `min(a,b)`, `max(a,b)` | 関数 |

文脈ごとの変数:

| 文脈 | 変数 |
|---|---|
| `[[io]]` の `value` / `read` | `data`, `port`, `old` (書き込み前の値) |
| `char_display` の `glyph` / `fg` / `bg` / `reverse` / `hidden` | `code`, `attr`, `col`, `row`, `frame` |
| `palette` の `color` | `v` (エントリの値) |
| `bitplane` の `index` | `i` (画素の生の値) |

これらの変数名はシグナル名に使わないでください。

## セクション

### `[machine]`
```toml
name = "PC-8801FH"
rom_dir = "../ROM/PC-8801FH"   # ROM ファイルの場所 (定義ファイルからの相対)
keyboard = "pc88_keyboard.toml" # 画面キーボード (省略時は generic_keyboard.toml。"pad" ならゲームパッドだけ)
keyboard_lamps = "!ppi_pc[6]"   # 機種のポートが点けるキーボードのランプ (式。ビットごとに 1 つ。省略可)
```

### `[[module]]` — サブアセンブリ (部品の再利用)
```toml
[[module]]
file = "parts/pc80s31.toml"
prefix = "disk"                       # モジュール内の名前はすべて "disk.xxx" になる
connect = { host_io = "main_io" }     # モジュール内の名前 → 外側の名前
```
モジュールファイルは普通の定義ファイルと同じ書式です。`connect` に書いた名前だけが
外の世界とつながり、それ以外 (デバイス・シグナル・アドレス空間・クロック・リージョン) は
`prefix.` 付きになるので、同じモジュールを複数回使っても衝突しません。
モジュールの内容は本体の後に読み込まれるので、モジュールの `[[map]]` は本体の規則より
優先されます (拡張ボードが本体のメモリに重なる、という向き)。
`connect` で本体のスイッチやアドレス空間を渡すこともできます (例: `parts/pcg.toml` の `model`)。
モジュール自身の `[[signal]]` を、本体が定義している名前につなぐと、本体のものが使われます。つながなければ
モジュールの式が既定値です (例: `parts/pc80s31.toml` の `attached`)。

### `include`
```toml
include = ["common.toml"]   # 名前空間なしでそのまま取り込む (配列は連結、テーブルはマージ)
```
取り込んだ定義に後から足すには、同じ `name` の項目に `extend = true` を書きます。新しい項目は作らず、先の項目に
混ぜます (配列は連結、テーブルはマージ、ほかの値は置き換え)。`[[device]]` のほか、`[[signal]]` など `name` のある項目に使えます。`[[module]]` は `prefix` が同じものに混ぜます
(`file` だけを書けば、接続はそのままで中身の部品が替わります)。
```toml
[[device]]
name = "dma"
extend = true
io = [{ space = "io", base = 0x29, reg = 20, count = 1 }]   # ポートが 1 つ増える
inputs = { below_1mb = "p439[2]" }
```

### `[scheduler]`
`quantum_us` — 複数 CPU を交互に実行する最大時間幅 (既定 20µs)。

### `[[switch]]` — ホストから操作できるスイッチ
```toml
[[switch]]
name = "clock8m"
label = "CPU clock"
default = 1
choices = [{ label = "4MHz", value = 0 }, { label = "8MHz", value = 1 }]
```
スイッチもシグナルなので、クロック・メモリマップ・ポートの式から参照でき、
実行中に変えると**即座に**反映されます。

スイッチの追加キー:
```toml
label_ja = "BASICモード"     # 日本語表示用 (choices の各要素にも label_ja を書ける)
reset = true                  # ROM が起動時にしか読まない設定: 変更するとリセットする
group = "setup"               # 分類。下の [[switch_group]] があれば、そのページに入る
was = { switch = "dipsw1", shift = 3 }   # 以前の定義でのスイッチ: 値は (dipsw1 >> 3) & mask (既定 1)
```
`was` を書くと、以前の名前で保存された設定や `--set dipsw1=…` が、分けた後のスイッチに引き継がれます。

設定メニューで、同じ `group` のスイッチを 1 つのページにまとめるには:
```toml
[[switch_group]]
name = "setup"
label = "Start-up settings"
label_ja = "初期設定"
```
PC-8801 の初期設定と RS-232C 設定は `parts/pc88_setup.toml` にあり、ほかの PC-8801 の定義からも `include` で使えます。

### `[[gamepad]]` — ゲームパッドをキーボードとして使う割り当て
```toml
[[gamepad]]
label = "Ten-key 2468 + Space"
label_ja = "テンキー 2468 + スペース"
up = "Numpad8"            # ホストのキー名 (キーマップと同じ W3C 名)
down = "Numpad2"
left = "Numpad4"
right = "Numpad6"
buttons = ["Space", "KeyX", "KeyZ", "Enter", "ShiftLeft", "Escape", "Escape", "KeyP"]  # A B X Y L R Select Start
```
複数書くと「設定 > ゲームパッド」で選べます。マシンに `joystick` 部品があれば
「ジョイスティックとして」も選べ、それが既定になります。選んだ割り当ては番号で覚えるので、足すときは
最後に足します (PC-8001 系のテンキー 1235 の割り当てがそうしてあります)。画面キーボードのゲームパッドも
同じ設定で送られます。

### `[[hotkey]]` — ホストのキー割り当て
```toml
[[hotkey]]
key = "F11"            # W3C KeyboardEvent.code 名
action = "toggle"      # reset / toggle / cycle / set / filter / fullscreen / fullscreen_bare
switch = "clock8m"     # toggle/cycle/set の対象
```
ホットキーに割り当てたキーはエミュレートするマシンには渡りません。

### `[[boot_key]]` — 押しながらリセットするキー
```toml
[[boot_key]]
label = "STOP: keep the program"      # キーの名前 + ": " + 働き
label_ja = "STOP: プログラムを残す"
keys = ["Pause"]                      # ホストのキー名 (キーマップと同じ W3C 名)。複数なら同時に押す
hold_ms = 1500                        # リセットから離すまでの時間 (エミュレーション時間、既定 2000)
```
起動時に ROM が見るキーです。1 つでもあると、「システム」のリセットの行の右半分が「押しながら ▶」になり、
その先のページに並びます。メニューが長くならないよう、1 機種 3 つまでにします。`hold_ms` は ROM がキーを見る時刻より
長くします (MSX2 のディスク ROM は約 5.5 秒後)。MCP の `reset` では `boot_key` に `: ` の前の名前を渡します。

### `[clock.<名前>]` — クロックドメイン
```toml
[clock.cpu]
hz = "clock8m ? 7987200 : 3993600"
```

### `[[latch]]` / `[[signal]]`
```toml
[[latch]]
name = "port31"
reset = 0x00

[[signal]]
name = "int_mask"
expr = "portE6[2] | (portE6[1] << 1) | 0xF8"
```

### `[[region]]` — RAM / ROM
```toml
[[region]]
name = "n88ext"
size = 0x8000
files = [{ file = "n88_0.rom", offset = 0 }, { file = "n88_1.rom", offset = 0x2000 }]
optional = false
fill = 0x00
```
ファイルがないとき、先に書いたリージョンの一部で代える (そのリージョンが読めたとき。例: 漢字 ROM の中の文字フォント)。
```toml
[[region]]
name = "font"
size = 0x800
file = "font.rom"
fallback = { region = "kanji1", offset = 0x1000 }
```
`files` の各ファイルには、無いときに代わりに読むファイルを `alt` で書けます (例: 足りないフォントを別のフォントで代える)。
```toml
files = [{ file = "CGROM60.66", offset = 0 }, { file = "CGROM66.66", offset = 0x2000, alt = "CGROM60.66" }]
```
`fallback` もないときに `optional = true` なら、`fill` の値のまま進みます。

読み込んだあとで変えるバイトは `patch` に書きます (近い機種の ROM で代えるときのため。ファイルは変わりません)。
すべての `old` が一致したときだけ変え、別の ROM なら何もしません。
```toml
patch = [{ offset = 0x352A, old = [0x80, 0x0E], new = [0x80, 0x0E] }]   # old と new は同じ長さ
```

電池で保持する RAM には `battery` を書きます。終了しても内容が残り、「設定 → 電池で保持する記憶」で初期化すると `fill` に戻ります。
`label` / `label_ja` は画面での呼び名です。一部だけなら `start` (先頭)、`step` (間隔、既定 1)、`count` (バイト数、既定は末尾まで) で選びます。
```toml
[[region]]
name = "sram"
size = 0x4000
battery = { label = "SRAM", label_ja = "SRAM" }

[[region]]
name = "tvram"     # PC-9801: メモリスイッチ 1〜8 だけが残る
size = 0x4000
battery = { label = "Memory switches", label_ja = "メモリスイッチ", start = 0x3FE2, step = 4, count = 8 }
```
時計 IC (`rp5c01`・`upd1990`・`x1_sub`) は書かなくても残ります。呼び名は `[[device]]` の `battery_label` / `battery_label_ja` で変えられます。

ROM ファイルは、データ置き場の `<機種名>/ROM`、定義の `rom_dir`、内蔵のもの (`machines/` の下の
`*.rom` と、`*.asm` をビルド時にアセンブルしたもの。`roms/x/y.asm` は `roms/x/y.rom` として見える) の
順に探します。
`machines/roms/` のソースは `emu-asm` の書式 (crates/emu-asm/src/lib.rs の先頭) で書きます。
`file = "roms/msx2/opll.rom"` のように `machines/` からのパスで書くと、`rom_dir` がどこでも内蔵のものを指します
(利用者の ROM の置き場所を `rom_dir` に残したまま、内蔵の ROM も使うとき)。

### `[[space]]` / `[[iospace]]`
```toml
[[space]]
name = "main"
addr_bits = 16
page_bits = 8      # バンク切り替えの最小単位 (256 バイト)

[[iospace]]
name = "main_io"
mask = 0xFF        # ポートアドレスのデコード幅
```
`hook = { device = "名前", when = "信号" }` を書くと、信号が 0 でない間、その空間へのすべての書き込みは
各ポートではなくその部品に `IO_HOOK | ポート` のレジスタとして渡り、読み出しは通常どおり行う前に部品へ
知らせます (X1 の VRAM 同時書き込み)。

#### ウェイト
アクセスごとに CPU のクロックを足すウェイトは 4 か所で書けます。どれも数値か式で、式に使った信号が
変わると値が更新されます (毎アクセスで式を計算はしません)。
* `[[map]]` の `wait`: その規則のページへのアクセス (ROM と RAM で違う、など)
* `[[space]]` の `wait`: その空間へのすべてのアクセス (命令フェッチも含む。表示回路がバスを使う期間など)
* `[[iospace]]` の `wait`: すべてのポートアクセス
* `z80` の `inputs = { m1_wait = "..." }`: 命令フェッチ (M1) ごと

表示のタイミングで CPU を止めるものは部品で書きます。
* `[[map]]` の `hold = "部品名"`: そのページへのアクセスの前に部品に問い合わせ、部品が CPU を待たせる
  (`blank_wait`: 表示中のアクセスは次の水平帰線まで WAIT。MZ-700 の VRAM。
  `vram_snow`: 待たせずに、表示中のアクセスの位置に黒い線を出す。PC-8801 V1S の高速描画)
* `[[space]]` の `hold = "部品名"`: 命令フェッチも含め、その空間へのすべてのアクセスの前に問い合わせる。
  `hold_when` に式を書くと、それが 0 でない間だけ (`line_wait`: 各ラインの決まった部分では CPU がバスを使えない。
  PC-8801 V1S で GVRAM を選んでいる間)
* `upd3301` の `cpu` / `dmac` / `busreq_x100`: テキスト DMA が表示ラインごとに CPU を止める (PC-8001 / PC-8801)

```toml
[[space]]
name = "main"
wait = "ppi_pc[1] && !bus_vblank && !bus_hblank"   # 表示中のラインの表示期間は +1

[[map]]
space = "main"
range = [0x0000, 0x1FFF]
read = "basic"
wait = "portF3[6]"                                 # ROM ウェイト (ポートで切り替え)
```

### `[[map]]` — メモリマップとバンク切り替え
後に書いた規則が前の規則を上書きします。`when` が偽の規則は無視されます。

```toml
[[map]]
space = "main"
range = [0x6000, 0x7FFF]
read = "n88ext"                      # 対象 (下表)
offset = "port32[1:0] * 0x2000"      # 対象内のオフセット (式)
when = "(port31 & 6) == 0 && !port71[0]"
```

| 対象の書き方 | 意味 |
|---|---|
| `"ram"` | リージョン |
| `"@alu"` | デバイスのメモリハンドラ |
| `"io:mmio"` | I/O 空間へ転送 (メモリマップド I/O。オフセットがポート番号) |
| `"none"` | 何もない (読むと `unmapped` 値) |

`read` / `write` / `rw` で読み書きを別々に指定できます。`write` を省くと書き込みは下の規則へ
落ちます (PC-88 の「ROM 領域への書き込みは裏の RAM へ」)。

### `[[io]]` — ポートのグルーロジック
```toml
[[io]]
space = "main_io"
port = [0x54, 0x5B]                     # 単一ポートまたは範囲
write = ["pal0", "pal1", "pal2", "pal3", "pal4", "pal5", "pal6", "pal7"]  # 範囲の n 番目 → n 番目
value = "port32[5] ? (...) : (...)"     # 書き込む値 (既定 data)
read = "(gvsel == 3 ? 0 : (1 << gvsel)) | 0xF8"

[[io]]
space = "main_io"
port = 0x32
latch = "port32"                        # write=port32, read=port32 の省略形
```

### `[[device]]` — 部品
| キー | 意味 |
|---|---|
| `name`, `type` | インスタンス名と部品の種類 |
| `clock` | クロックドメイン |
| `io` | `{ space, base, count?, reg?, dir?, step?, cycle?, stride? }` またはその配列。`step`: 1 つのレジスタに割り当てるポートの数 (ミラー)、`cycle`: この数のレジスタで繰り返す (例: `{ base = 0x1A00, count = 0x100, cycle = 4 }` で 1A00h〜1AFFh がレジスタ 0〜3 の繰り返し)、`stride`: 次のレジスタまでのポート数で、間のポートには割り当てない (16 ビットバスの奇数番地だけにあるチップ。`count` はレジスタの数) |
| `inputs` | 入力ピン → シグナル名 / 式 / 定数 |
| `outputs` | 出力ピン → シグナル名 |
| `volume` | 音を出す部品の音量 |

## 画面の組み立て

```
 layer devices (各自のネイティブ解像度)        screen (仮想ビットマップ)         ホスト
 ┌ bitplane / char_display / upd3301_text ┐ → 重ね合わせ・スケーリング → 引き伸ばし・フィルタ
 └ palette (エントリはシグナル/式)          ┘   (enable 式で表示切替)        (フロントエンド)
```

```toml
[[device]]
name = "screen"
type = "screen"
width = 640
height = 400
aspect = 1.3333                 # 表示時の縦横比
blank = "!crtc_display"         # 真の間は黒
# size_of = "text"              # このレイヤーの部品が描いた大きさを、そのまま画面の大きさにする (PC-9801VM2。
                                # GDC の設定で 400 ラインより高くなる)
inputs = { vsync = "vrtc" }     # 立ち上がりで 1 フレーム合成 (無ければ fps で周期合成)
layers = [                      # 奥から手前へ
  { device = "gfx_color", enable = "port31[3] && port31[4]" },
  { device = "gfx_hi_top", enable = "...", y = 0, h = 200 },   # 配置先の矩形も指定可
  { device = "text", enable = "!port53[0]" },
]
```
レイヤーの透明画素 (alpha 0) の下は奥のレイヤーが見えます。

## 部品一覧

| type | 内容 | 主なパラメータ / ピン |
|---|---|---|
| `z80` | Z80 CPU | `space`, `iospace`, `int_ack`, `int_vector`, `m1_wait`, 調査用 `trace`/`trace_len`/`trace_freeze_pc`/`trace_freeze_after`; in: `int`, `nmi`, `m1_wait` (式で M1 ウェイト。指定すると `m1_wait` 値より優先), `busreq` (0 以外の間は命令の切れ目で止まり、状態はそのまま。FM-7 の Z80 カード) |
| `mc68000` | MC68000 CPU (24 ビットアドレス。アドレスエラー、バスエラー (`bus_error`: マップの無いアドレス)、トレース、STOP、RESET 命令) | `space`, `reset_base` (リセットベクタを読むアドレス), `bus_error`, `int_ack` (レベル → ベクタを返す部品。他のレベルはオートベクタ); in: `irq1`〜`irq7` (7 は立ち上がりで受け付ける); out: `reset` |
| `mc68030` | MC68030 / MC68EC030 CPU (68020・68030 の追加命令とアドレッシング、VBR・CACR、割り込みとマスターの 2 つのスタック、例外フレームの形式 0・1・2・A・B。バスエラーは命令を取り消し、RTE でやり直す。MMU のレジスタは読み書きできるだけで変換はしない。入力 `fpu` が 1 なら MC68882 が付く: 全命令、10 進形式、`FSAVE`、例外。無ければその命令はライン F 例外。時間はキャッシュとバスの待ちを入れた近似) | `mc68000` と同じもの、`areas` (64KB 単位の範囲ごとのバス: `{ range, width = 8 / 16 / 32, cycles, cache }`。速さだけに効く); in: `fpu` (リセットのときに見る) |
| `v30` / `i8086` | V30 (80186 の追加命令と V30 の拡張命令込み) / 8086 CPU。入力 `fpu` が 1 なら 8087 が付く (リセットのときに見る) | `space`, `iospace`, `int_ack`; in: `intr`, `nmi`, `fpu`; out: `fpu_int` (8087 の割り込み) |
| `i486sx` | i486SX CPU (リアル・プロテクト・仮想 86 モード、ページング。FPU なし)。リセットは FFFFFFF0h から | `space`, `iospace`, `int_ack`, `int_vector`, `reset_port` (書くと CPU だけリセット), `top_rom` (4GB の終わりに見える、1MB の終わりのバイト数。既定 128KB), `top_map` (代わりに、4GB の最後の 1MB を置く空間の番地), `chip_id` (リセット後の DX), `fill_port` (読むと bit 2 が、データの読み込みで内蔵キャッシュの行が埋まったかを示す。PC-98 は 43Dh), 調査用 `trace`/`trace_len`; in: `intr` (レベル), `nmi` (立ち上がり), `a20` (既定 1), `reset` (立ち上がりで CPU だけリセット) |
| `i486dx` | FPU のある i486DX。ほかは `i486sx` と同じ。x87 の全命令を 80 ビットで計算する | `i486sx` のものと `fpu_port` (書くと、エラーで止めていた FPU が先へ進む。PC-98 は F8h); out: `ferr` (CR0.NE = 0 のときの FPU のエラー) |
| `m6809` | MC6809 CPU (I/O 空間は無く、周辺はメモリマップに置く) | `space`, 調査用 `trace`/`trace_len`; in: `irq`, `firq` (レベル), `nmi` (立ち上がりで受け付ける。プログラムが S を設定するまでは無視), `halt` (0 でない間、命令の切れ目で止まる) |
| `i8255` | PPI (モード 0) | in/out: `pa`, `pb`, `pc`; `sync`, `idle` (入力に設定されている間の出力の値。既定 0xFF、0 ならプルダウン) |
| `i8253` | インターバルタイマ | `clocks`, `audio` (カウンタ番号またはその配列), `rate` (同じく。UART のクロックにするカウンタで、`outN` の変化の代わりに周波数を `hzN` に出す); in: `gate0-2`, `clk0-2`, `sound0-2` (スピーカーへの接続); out: `out0-2`, `hz0-2` |
| `i8251` | USART (調歩同期) | in: `rxd`, `rxd2` (2 つめの受信元), `dsr`, `cts`, `rate` (16 分周のときのビット/秒。0 = 書いたらすぐ送る。既定), `connected` (既定 1。0: 無い); out: `rxrdy`, `txrdy`, `txempty`, `txd`, `rxen` (受信許可), `rts`, `dtr`, `brk`, `baud` (実際の速度), `format` (データ長など) |
| `serial_port` | シリアルポートの端子。ホストが COM ポートや TCP をつなぐ (`Machine::serial_ports`)。届いた文字は `rate` の速さで 1 つずつ UART に渡す | `label`, `label_ja`; in: `txd`, `rate`, `format`, `select` (UART がこのポートを使っている。既定 1), `hold` (UART が前の文字を持っている間は 200ms まで待つ), `rts`, `dtr`, `brk`; out: `rxd`, `cts`, `dsr`, `cd` (何もつないでいなければ `cts` と `dsr` は 1、`cd` は 0), `plugged` (何かつないである) |
| `serial_tape` | UART で読むテープ (.cmt/.t88) | `leader_s`, `frame_bits`; in: `motor`, `select`, `baud`, `txd`, `hold` (UART が受け取れない間は待つ), `fast` (高速読み込み); out: `rxd`, `carrier` |
| `pulse_tape` | パルス幅方式テープ (MZ .mzf/.mzt)。録音も可。`remote` をつなぐと MZ の M-ON: 立ち上がりごとにモーターのフリップフロップが入り切りし (電源投入時は切)、入っている間だけテープが動く | `short_us`, `long_us`; in: `motor`, `wdata`, `remote`; out: `rdata`, `sense` (PLAY / RECORD が押されている), `motor_on` (押されていてモーターも入っている。MZ の PC4) |
| `i8257` | DMAC (レジスタ) | query: `ch2.addr` など |
| `upd3301` | CRTC + フレームタイミング | in: `line_hz`, `lines`, `vrtc_lines` (この 2 つは CRTC が設定されるまでの値。その後の 1 画面のライン数は、設定された (行数 + 帰線の行数) × 文字の高さ); out: `vrtc`, `display`; テキスト DMA のバス占有: `cpu`, `dmac`, in: `busreq_x100` (転送 1 バイトあたりの CPU クロック x100、0 = なし), `busreq_on` |
| `p66_disk` | PC-6601 の内蔵ドライブ: uPD765A と 1KB の DMA バッファ。レジスタ 0-3 バッファ (D0h〜D3h。位置はポートの上位アドレス)、4 D4h、5 D6h、6 D8h、7 DAh (転送量 (0Fh - n) x 256)、8 DCh (FDC ステータス)、9 DDh (FDC データ)、10 DEh、11 B1h (bit 2: 外付け)、12 B2h (FDC 割り込み中 FFh)、13 B3h。`dd = 1` で PC-6601SR の 80 トラック (1DD) ドライブ: 1DD のディスク (D88 のメディア種別 10h) はシリンダ n がトラック 2n、1D のディスクは PC6001VX と同じくシリンダ n がイメージのトラック n (1D のトラック t は 2t にあるので、プログラムがダブルステップする)。新規ディスクは 1DD (トラック 18 に 1D のディスク BASIC のディレクトリ) | `drives`, `slot_prefix`, `sector_gap_us`, `dd` |
| `upd765` | FDC + D88 ドライブ (MSX の 720KB / 360KB `.dsk` も、X68000 の XDF・DIM も)。SENSE DRIVE STATUS は INT を出さない。SENSE INTERRUPT STATUS はシークの終了を、ディスクの出し入れによるレディ変化より先に返す。書き込み禁止 (D88 ヘッダの 1Ah = 10h か読み取り専用のファイルで入り、メニューで切り替え) は ST3 の bit 6 で見え、WRITE DATA / WRITE DELETED DATA / FORMAT TRACK は異常終了 + ST1 NW | `drives`, `slot_prefix`, `byte_us`, `gap3`, `seek_without_disk` (1: ディスクのないドライブでも SEEK / RECALIBRATE が正常終了。既定 0 はノットレディで異常終了。どちらでも `drives` を超えるつながっていないドライブの RECALIBRATE は異常終了 + EC。PC-80S31 の ROM は正常終了したドライブを数える), `check_density` (1: セクタの記録密度 (FM/MFM) がコマンドの MF と合わないと読めない); in: `tc` (立ち上がりでターミナルカウント), `hd_mode` (つないだとき: bit n = 1 でドライブ n が 2HD モード。密度の違うディスクは読めず、フォーマットでその密度になる), `ready` (つないだとき: bit n がユニット n の READY。ディスクの有無は見ない。コマンドの合間に見て、変わると INT を出し、SENSE INTERRUPT STATUS が C0h + ユニット (ノットレディになったときは C8h + ユニット) を 1 つずつ返す。X68000 は 4 ユニットに同じ 1 本をつなぐ), `mode_144` (つないだとき: bit n = 1 でドライブ n が 1.44MB モード。1.44MB のディスクはそのモードだけで、ほかはそれ以外だけで読める); out: `int`, `drq` (`dma = true`) |
| `pc98_softdip` | 後の PC-98 のソフトウェア DIP スイッチ。レジスタ 0〜11 スイッチ (841Eh + 100h × n、2 バンク。電池で残り、リセットでも消えない)、12 バンク (8F1Fh)、13〜16 タイムスタンプ (5Ch〜5Fh、307.2kHz)、17 CPU の速度 (534h。bit 0 が変わると CPU をリセット。速さは変わらない) | `wait_cycles` (5Fh の書き込みの待ち); out: `sw0`〜`sw11` (1 つ目のバンク), `bank`, `cpu_reset` |
| `pc98_sasi` | PC-9801-27 相当の SASI ハードディスクインターフェイス。レジスタ 0 データ (80h)、1 制御 OCR (82h 書き: CHEN・NRDSW・SEL・RST・DMAE・INTE) / 状態 ISR (82h 読み: NRDSW = 1 で REQ・BSY・MSG・C/D・I/O・INT、0 でドライブ種別 5MB 000 / 10MB 001 / 20MB 100 / 40MB 110 / なし 111)、2 DMA 応答。ドライブ #1・#2 は ID 0 のコントローラの LUN 0・1 (スロット `hdd0`・`hdd1`)。DMAE: データフェーズの間 DRQ、TC 以後は DMAE を書き直すまで止まる。INTE: ステータスフェーズ (と DMA を使わないデータフェーズ) で INT。イメージ: `.hdi`・`.nhd`・`.thd`・ベタ (256 バイトセクタ)。新しいディスク: 5 / 10 / 20 / 40MB の `.hdi`。ターゲット側 (SASI コマンド: TEST UNIT READY・REZERO・REQUEST SENSE・FORMAT・READ(6)・WRITE(6)・SEEK ほか) は `emu-chips` の `sasi.rs`、イメージ形式は `hdimage.rs` で、ほかの機種と共用 | `slot_prefix` (`hdd`); in: `tc`, `connected` (0: ボードなし。既定 1); out: `irq`, `drq` |
| `pc98_ide` | 後の PC-98 に内蔵の IDE ハードディスクインターフェイス (ATA のドライブは `emu-chips` の `ata.rs`)。レジスタ 0・1 データ (640h・641h。16 ビットで)、2 エラー / 機能 (642h)、3 セクタ数 (644h)、4 セクタ (646h)、5・6 シリンダ (648h・64Ah)、7 ドライブ / ヘッド (64Ch)、8 状態 / コマンド (64Eh)、9 別の状態 / 制御 (74Ch)、10 ドライブアドレス (74Eh)。イメージ: `.hdi`・`.nhd`・ベタ (512 バイトセクタ)。新しいディスク: 40 / 80 / 120 / 240 / 500MB の `.hdi` | `drives` (2), `slot_prefix` (`ide`), `rom` (IDE の BIOS の領域。中身が無ければ `present` は 0); out: `irq`, `present` (リセットのときにディスクがあったか) |
| `pcm86` | PC-9801-86 の PCM (32KB の FIFO)。レジスタ 0 サウンド ID と OPNA のマスク (A460h)、1 状態 / 音量 (A466h)、2 制御 (A468h)、3 形式 / 割り込みの残りバイト数 (A46Ah)、4 データ (A46Ch)、5 ミュート (A66Eh)。再生のみで、録音は無音 | `id` (A460h の上位 4 ビット。既定 4), `volume`; in: `connected` (既定 1); out: `irq`, `opna_on` (OPNA がマスクされていなければ 1) |
| `pc98_scsi` | PC-9801-55 の SCSI インターフェイス。WD33C93 (`emu-chips` の `wd33c93.rs`、イニシエータだけ) とバスのハードディスク (スロット n = SCSI ID n)。レジスタ 0 チップのレジスタ番号 / 補助ステータス (CC0h)、1 そのレジスタ (CC2h)、2 DMA の入 / 切とチャネル (CC4h)、3 DMA 応答。番号 30h はボードのもの (ビット 6 ROM のバンク、2 割り込み許可、1 リセット)、33h は割り込みと ID のスイッチ。チップのコマンド: リセット、選択 (ATN 有 / 無)、選択して転送、転送、ACK を下げる、切断。ディスクは NEC 製と答え、MODE SENSE にイメージの形 (ヘッド・セクタ・シリンダ) を出す。イメージ: `.hdi`・`.nhd`・`.thd`・512 バイトブロックのベタ | `slot_prefix` (`"scsi"`), `ids` (4), `sizes` (新しいディスクの MB), `dma` (0); in: `int_sel`, `connected`; out: `irq`, `drq`, `bank` |
| `mb89352` | 富士通 MB89352 SCSI プロトコルコントローラ (SPC。イニシエータだけ) とバスのハードディスク (スロット n = SCSI ID n、LUN 0)。レジスタ 0 BDID、1 SCTL、2 SCMD、4 INTS (1 を書いて消す)、5 PSNS / SDGC、6 SSTS、7 SERR、8 PCTL、9 MBC、10 DREG、11 TEMP、12〜14 TC。SCMD: 選択 (応答で COMMAND COMPLETE、無ければ TIME OUT。TEMP = 0 で INTS を消すと 2 度目の TIME OUT で諦める)、転送 (TC バイトを DREG で。PCTL のフェーズと違えば SERVICE REQUIRED)、ACK の手動ハンドシェイク、RST。DREG は待たせず、SSTS が FIFO の空・満杯をターゲットのフェーズどおりに見せる。ターゲットが手放すと DISCONNECTED。ターゲット側 (`emu-chips` の `scsi.rs`: TEST UNIT READY・REZERO・REQUEST SENSE (拡張センス)・FORMAT UNIT・READ / WRITE (6)・(10)・SEEK・INQUIRY・MODE SELECT / SENSE・START STOP・READ CAPACITY・VERIFY ほか。ディスクを入れた直後の 1 回は UNIT ATTENTION)。イメージ: `.hds` (512 バイトブロックのベタ)・`.hdi`・`.nhd`。新しいディスク: `sizes` の MB | `slot_prefix` (`scsi`), `ids` (8), `sizes` ([20, 40, 100, 200]); out: `int` (SCTL で許可したとき INTS ≠ 0), `drq` |
| `mb8877` | MB8877 / MB8876 (WD1793 系) FDC + D88 ドライブ。レジスタ 0 コマンド/ステータス, 1 トラック, 2 セクタ, 3 データ。書き込み禁止はタイプ I のステータス bit 6 で見え、WRITE SECTOR / WRITE TRACK は WRITE PROTECT で終わる | `drives`, `slot_prefix`, `invert` (MB8876 の反転バス), `motor_on_ms`, `motor_off_ms`; in: `drive`, `side`, `motor`, `connected`; out: `drq`, `intrq` |
| `pc6031` | PC-6001 用ミニフロッピーディスクユニット (コマンドレベル、8255 ハンドシェイク 4 ポート) | `drives`, `slot_prefix`, `sr` (1: PC-6031SR。高速転送 11h/12h、メモリ読み出し 0Bh、モード設定 17h (1D/1DD) を受け付ける。新規ディスクは 80 トラックの 1DD で、トラック 18 に 1D のディスク BASIC のディレクトリ); in: `connected` (見えるドライブ数、0 = 未接続) |
| `rom_cartridge` | ROM カートリッジのスロット (挿した内容をリージョンへ複写、空は FFh) | `region`, `label`, `extensions` |
| `port_rom` | ポートから 1 バイトずつ読む ROM カード (FM-7 の EXAS-FM)。レジスタ 0: カウンタの指すバイト (読む)、1: カウンタを進める (書く)、2: カウンタを 0 に (書く)。空と終わりの先は FFh | `label`, `extensions`, `max_size` |
| `p6_cartridge` | PC-6001 のカートリッジスロット (通常 ROM / 戦士のカートリッジ、大きさで判定)。`@名前` の規則で、オフセットの bit 16-19 が種類 (0/1: 外部 ROM の前半/後半、2: 外部 RAM、3: 6000h-7FFFh への書き込み)、bit 0-15 が CPU アドレス | `ram`, `exram`; in: `f2` (ポート F2h) |
| `upd1990` | カレンダー時計 | `variant` ("1990"/"4990"), `time_source` ("host"/"emulated"), `utc_offset_hours` (既定: ホストのタイムゾーン); in: `cmd`, `din`, `stb`, `clk`; out: `dout` |
| `sn76489` | SN76489 (矩形波 3ch + ノイズ)。1 つの部品に複数のチップを持てる: レジスタ 0 はすべてのチップ、1 から順に各チップへ書く | `chips`, `pan` (チップごとの左右 -1〜1); クロックは部品の `clock` |
| `z80pio` | Z80 PIO (モード 0/1/3、モード 3 の AND/OR 割り込み、モード 2 のベクタ)。CPU の `int_ack` に指定する。ハンドシェイク線は無し | レジスタ 0 A データ, 1 B データ, 2 A 制御, 3 B 制御; in: `pa`, `pb`; out: `pa_out`, `pb_out`, `int` |
| `quickdisk` | シャープのクイックディスクと、それを動かす Z80 SIO (チャネル A の bisync 受信・送信、B の DTR/DCD)。`.qdf` / `.mzt` | レジスタ 0 A データ, 1 B データ, 2 A 制御, 3 B 制御 |
| `ym2151` | YM2151 OPM (FM 8ch、LFO、ノイズ、ステレオ)。レジスタ 0 アドレス / ステータス, 1 データ / ステータス (bit 7 BUSY: データ書き込みから 64 クロック、bit 1-0 タイマー)。サンプリングはクロック / 64 | `fm_volume`; in: `connected` (0 = ボードなし); out: `irq`, `ct` |
| `z80ctc` | Z80 CTC (カウンタ / タイマー 4ch、モード 2 のベクタ)。レジスタ 0〜3 がチャンネル | `link` (`[[0, 3]]`: ch0 のゼロカウントで ch3 を数える), `trg_hz` (`[0, 2000000, 2000000, 0]`: CLK/TRG に入っている一定のクロック。0 なら `trg` を使う); in: `trg0`〜`trg3`, `connected`; out: `int`, `zc0`〜`zc3`, `hz0`〜`hz3` (1 秒あたりのゼロカウントの回数。ボーレートのクロック用) |
| `z80_daisy` | Z80 のモード 2 割り込みのデイジーチェーン。CPU の `int_ack` にこれを書くと、要求している最初の部品に応答を渡す。応答した部品は CPU が RETI を実行するまで処理中で、そのあいだはそれ自身と後ろの部品は割り込めない (処理ルーチンが EI しても、割り込めるのは前の部品だけ) | `devices` (優先順); in: `int0`, `int1`, ...; out: `int` |
| `x1_sub` | X1 のサブ CPU (キーボード、カセットデッキ、時計、TV) をコマンドレベルで。レジスタ 0 がポート 1900h。キー割り込みのベクタは応答時に返す。`turbo = true` で X1turbo の動き (E3h のゲームキーは B モードだけ、E6h は今の修飾キーを返す) | `keymap`, `turbo`; in: `cmt_out` (8255 PC0), `mode_b` (turbo: 1 = キーボードの B モード。ゲームキーと 50 音配列のカナ); out: `int`, `obf` (PB5), `ibf` (PB6), `brk` (PB0), `ear` (PB1); メディア `tape` (.tap) |
| `x1_video` | X1 の画面 (HD46505 CRTC、テキスト・属性・PCG、グラフィック 3 プレーン、パレット、プライオリティ)。レジスタは I/O アドレスそのもの (1000h〜18FFh, 2000h〜FFFFh を `reg` = `base` で割り当てる)。`IO_HOOK` で同時書き込み。`turbo = true` で X1turbo の高解像度 (CRTC の 1 フレームが 400 ラスターを超えると 400 ライン)、1FD0h (24kHz のドットクロック、16 ラスター文字と ANK 8x16、2 ページの交互表示 / 表示 / CPU のグラフィックページ、高速 PCG モード、KSEN)、1FE0h (ブラッククリップ)、3800h〜3FFFh の漢字 VRAM と 16 ライン PCG (1FB0h〜1FEFh も割り当てる)。`z = true` で turbo Z の 1FB0h・1FB8h〜1FBFh (テキストパレット)・1FC0h〜1FC5h と 4096 色のアナログパレット | `font`, `turbo`, `z`, `kanji` (FNT1616.X1、漢字 VRAM 用), `ank16` (FNT0816.X1), `gvram_pages` (turbo: 2、1 = 増設なし), `cpu` と `clock` (高速 PCG モードで帰線期間まで止める CPU); in: `pc` (8255 ポート C: bit 6 で 40 桁のドットクロック、bit 5 の立ち下がりで同時書き込み); out: `vdisp`, `vsync`, `dam` |
| `x1_kanji` | X1 の漢字 ROM インタフェース (0E80h〜0E82h) | `kanji` (FNT1616.X1 のリージョン), `ank` (FNT0816.X1、任意) |
| `x1_emm` | X1turbo の EMM。レジスタ 0〜2 (0D00h〜0D02h) にアドレス (下位・中位・上位)、3 (0D03h) で読み書きするとアドレスが 1 進む | `size` (バイト。既定 1MB) |
| `z80dma` | Z80 DMA (転送・サーチ・サーチ転送、バイト / 連続 / バースト、オートリスタート、割り込みのベクタ (status affects vector))。レジスタ 0 がポート。1 バイトごとに CPU を止める (メモリ 3、I/O 4 クロック。タイミングバイトで変更)。ブロック長 n で n+1 バイト | `space`, `iospace`, `cpu`, `clock`; in: `rdy` (端子のレベル。有効なレベルは WR5 bit 3); out: `int` |
| `z80sio` | Z80 SIO (2 チャンネル。レジスタ、ステータス、モデム線、割り込みのベクタ)。レジスタ 0 A データ, 1 A 制御, 2 B データ, 3 B 制御。調歩同期の送受信 | チャンネルごと (`_a` / `_b`) に in: `cts`, `dcd` (1 = 有効、既定 1), `rxd`, `clk` (TxC・RxC のクロック Hz。0 = 書いたらすぐ送る。既定); out: `rts`, `dtr`, `brk`, `txd`, `rxfull` (受信の FIFO がいっぱい), `baud`, `format`。ほかに out: `int` |
| `ay8910` | AY-3-8910 / YM2149 (矩形波 3ch + ノイズ + エンベロープ、I/O ポート 2 つ)。レジスタ 0 アドレス, 1 データ書き込み, 2 データ読み出し。`bus_control = true` では BDIR/BC1 をレジスタで動かす (FM-7 の FD0Dh/FD0Eh): レジスタ 0 が機能 (bit 1-0: 0 何もしない、1 レジスタをデータラッチへ読む、2 ラッチをレジスタへ書く、3 ラッチをアドレスに)、1 がデータラッチ | `bus_control`; in: `porta`, `portb` (入力に設定したポートで読める値); out: `porta_out`, `portb_out`; クロックは部品の `clock` |
| `ym2413` | YM2413 OPLL (FM 9ch / 6ch + リズム 5 音、内蔵音色 15 + ユーザー音色)。レジスタ 0 アドレス, 1 データ | クロックは部品の `clock` (3.58MHz) |
| `tms9918a`, `v9938`, `v9958` | VDP (MSX / MSX2 / MSX2+)。レジスタ 0 VRAM データ, 1 ステータス / 制御, 2 パレット, 3 間接レジスタ (V99x8)。全画面モード、スプライト (モード 1・2)、V99x8 のコマンド、V9958 の YJK と横スクロール。レイヤーは 544x240 | `vram_kb`; out: `int`, `vsync` (screen の `vsync` へ); クロックはマスタークロック (21.477MHz) |
| `rp5c01` | RP5C01 時計 + RAM (4 ビット x 13 x 2 ブロック)。レジスタ 0 番号, 1 データ (`direct = true` ではレジスタ 0〜15 がチップのレジスタそのもの: X68000 の RP5C15) | `utc_offset_hours`, `direct` |
| `mc68901` | MC68901 MFP (GPIP 8 本、タイマー 4 個、USART (バイト単位)、優先順位つきベクタ割り込み 16 チャンネル)。レジスタ 0〜23 (GPDR〜UDR) | `clock_hz`; in: `gpip0`〜`gpip7`, `tai`, `tbi`, `rx` (値が変わるたびに下位 8 ビットを受信); out: `int`, `tx`, `rx_ready`, `tao`〜`tdo` |
| `hd63450` | HD63450 DMAC (4 チャンネル、バイト / ワード / ロングワード、アレイチェイン・リンクアレイチェイン・コンティニュー)。レジスタはチップの 256 バイト | `space`, `dack_space`, `cpu`, `cycles`; in: `req0`〜`req3`; out: `int`, `done0`〜`done3` (最後の転送でパルス: FDC のターミナルカウント) |
| `z8530` | Z8530 SCC (調歩同期の送受信。B チャンネルにシリアルマウス)。レジスタ 0 B 制御, 1 B データ, 2 A 制御, 3 A データ | `clock_hz` (PCLK と RTxC。0 = 書いたらすぐ送る。既定), `mouse`; チャンネルごと (`_a` / `_b`) に in: `cts`, `dcd`, `rxd`; out: `rts`, `dtr`, `brk`, `txd`, `rxfull`, `baud`, `format`。ほかに out: `int` |
| `msm6258` | MSM6258 ADPCM (再生)。レジスタ 0 コマンド / ステータス, 1 データ | `volume`; in: `rate` (Hz の式), `left`, `right`; out: `req` (DMA の要求) |
| `x68k_video` | X68000 の画面 (CRTC、ビデオコントローラ、グラフィック VRAM、テキスト VRAM の同時アクセスとマスク、ラスタコピー、スプライト / BG)。画面はフレームの表示期間の終わりにまとめて描く (ラスタ単位の効果は出ない) | `tvram`; out: `vdisp`, `cirq`, `hsync`, `vsync`, `tx_access` |
| `x68k_ioc` | X68000 の I/O コントローラ (FDC・FDD・HDD・プリンタの割り込みをレベル 1 で) と FDD のポート E94005h / E94007h | `fdc`, `drives`, `spin_up_ms` (500); in: `fdc`, `hdd`, `prn`; out: `int`, `ready` (アクセスドライブにディスクがありモーターが回りきると 0Fh) |
| `x68k_keyboard` | X68000 のキーボード (MFP の USART へキーコード、キーリピート、LED。キーマップに `[chars]` があれば文字入力: US 配列の記号もキートップどおり。`[right_ctrl]` は右 Ctrl を押しながらのキー: ホストに無いキー用) | `keymap`, `byte_us` (4160: 2400bps); in: `ready` (MFP が受け取れて、E8E007h の bit 3 で送信が許されているとき 1。それまでキーは待つ), `cmd`; out: `tx` |
| `x68k_sasi` | X68000 の SASI ポート (E96001h データ、E96003h 読み: MSG・C/D・I/O・BSY・REQ / 書き: SEL オフ、E96005h リセット、E96007h 選択)。ドライブはスロット n が ID n/2 の LUN n%2。イメージは HDF (256 バイトブロックのベタ。10MB 40788 ブロック・20MB 81048・40MB 162096) か `.hdi`・`.nhd`。新しいディスク: 10 / 20 / 40MB の HDF。ターゲット側は `emu-chips` の `sasi.rs` | `slot_prefix` (`hdd`), `drives` (4、16 まで); out: `int` (ステータスフェーズ: IOC の HDD 割り込み), `drq` (データフェーズ: DMA チャネル 1) |
| `msx_cartridge` | MSX のカートリッジスロット。各ページを `rw = "@名前"`, `offset` = そのページの CPU アドレスで割り付ける。64KB までは普通の ROM、それより大きいものは方式を推定 (ASCII 8KB / 16KB、コナミ、コナミ SCC と SCC 音源。32KB を超える ROM はファイル名に `ASCII16` / `ASCII8` とあればそれに従う) | `slot` (メディアの名前), `label`, `clock` (SCC 用) |
| `msx_slot_register` | 拡張スロットの FFFFh (2 次スロット選択レジスタ。読むと反転)。そのスロットの FF00h-FFFFh を `@名前` (`offset = 0xFF00`) にし、FFFFh 以外は `through` の空間に回す | `through`; out: `reg` |
| `msx_kanji` | MSX の漢字 ROM (D8h〜DBh: 第 1 水準・第 2 水準) | `region` |
| `msx_tape` | MSX のカセット (.cas を 1200 ボーの FSK にする。録音は波形から .cas に戻す) | in: `motor`, `wdata`; out: `rdata` |
| `rom_ports` | I/O レジスタを含む ROM のページ (ディスク ROM の末尾の FDC など)。`ports` の範囲はオフセットをポート番号として `iospace` へ、それ以外は `region` を読む | `region`, `offset`, `iospace`, `ports = [最初, 最後]` |
| `ym2608` | OPNA (FM 6ch + SSG + リズム + ADPCM)。レジスタ 0 アドレス / ステータス 0, 1 データ, 2 拡張アドレス / ステータス 1, 3 拡張データ。内部で 2 分周 (8MHz で YM2203 の 4MHz と同じ速さ) | `ram` (ADPCM 用リージョン), `rhythm` (8KB のリズム ROM のリージョン、任意), `rhythm_wav` (ROM の代わりの WAV 6 つ: BD SD TOP HH TOM RIM), `fm_volume`, `ssg_volume`, `rhythm_volume`, `adpcm_volume`; in: `porta`, `portb`, `connected` (0 = 取り付けていない); out: `irq`, `porta_out`, `portb_out` |
| `ym2203` | OPN (FM 3ch + SSG)。SSG だけ使えば AY-3-8910 代わり (クロックは AY の 4 倍)。`bus_control = true` では FM-7 の FM 音源カード (MB22459) のつなぎ方: レジスタ 0 (FD15h) がコマンド (0 何もしない、1 レジスタをデータラッチへ読む、2 ラッチをレジスタへ書く、3 ラッチをアドレスに、4 ステータスを読む、9 ポート A (ジョイスティック) を読む)、1 (FD16h) がデータラッチ。入力 `enable` が 0 の間 (カードなし) は読むと FFh、書いても無視 | `fm_volume`, `ssg_volume`, `bus_control`; in: `porta`, `portb`, `enable`; out: `irq`, `porta_out`, `portb_out` |
| `priority_intc` | 優先度割り込みコントローラ | `vector_base`, `vector_step`; in: `req0-7`, `mask`; out: `int` |
| `periodic` | 周期パルス / トグル | `hz`, `mode`; out: `out` |
| `matrix_keyboard` | キーマトリクス (ポート読み出し or ストローブ) | `rows`, `keymap`; in: `row`, `caps_on` (CAPS オンで SHIFT の向きが逆になる機種の CAPS の状態); out: `cols` |
| `joystick` | ホストのゲームパッド | `pad` (何台目か), `select_start` (既定 false: その端子に SELECT / START はなく、押すとキーボードの ESC と P になる。true: `state` に入れて機種側で読む); out: `state` (bit0 上, 1 下, 2 左, 3 右, 4〜 ボタン A B X Y L R Select Start) |
| `pcg8100` | HAL 研究所の PCG の文字パターン RAM。`variant = "pcg8100"` (既定): PCG-8100/8200/8800 (書き込みは制御の bit 4 の 1→0)。`variant = "pcg700"`: MZ-700 の PCG-700 (レジスタ 3 つ、アドレス 11 ビット、WE が 1 のあいだ書き込むたびに書く、リセットで制御 08h、パターン RAM はリセットで消えない)。`rw`/`write = "@名前"` のメモリハンドラは書き込みを `ram` の `ram_base` + オフセットに書き、オフセット `reg_offset`〜+2 はレジスタへも書く (DRAM を通して PCG-700 に届く書き込み) | `variant`, `font`, `cg_space`, `ram`, `ram_base`, `reg_offset`; in: `chars256`; out: `ctrl` |
| `p6_sub` | PC-6001 のサブ CPU (キーボード・カセット) と割り込み・タイマー | `keymap`, `sr` (1: mkIISR / 6601SR の割り込み。レジスタ 4-11 がベクタ B8h〜BFh、12 が FAh (マスク)、13 が FBh (ベクタ選択)。SR のコマンド 30h (TV 予約の書き込み: 続くバイトを FFh まで保存)、31h (TV 予約の読み出し: 割り込み 18h のあと保存したバイトを FFh まで)、32h (日付: 割り込み 1Ah のあと 月 << 4 \| 曜日 (月曜 0〜日曜 6)、日、時、分、秒の BCD 5 バイト。ホストの現地時刻) も受け付け、ポート 90h を読むたびに次のバイトが出る)、`cpu_hz` (SR のタイマー: SR モードで 56 クロック、互換モードで 1792 クロック x (`timer_div` + 1)); in: `sr_mode` (SR モード中 1), `vrtc` (立ち上がりで VRTC 割り込み、ベクタ 22h), `timer_on`, `timer_div`, `timer_vector`, `timer_mask`, `motor`, `rxrdy` (RS-232C の 8251 に文字がある: コマンド 0Ch のあと 1 回、ベクタ 04h で割り込む); out: `int`, `pc` |
| `p6_video` | PC-6001mkII の画面 (互換モードと mkII モード。PC-6001 では `c1 = 2` で互換モード固定) | `ram`, `font`, `vdg` (1: PC-6001 の MC6847 の色。テキストは暗い緑の地に明るい緑、グラフィックでは周辺も緑 / バフ); in: `base`, `c0`, `c1` |
| `p6sr_memory` | PC-6001mkIISR / PC-6601SR のメモリコントローラ。0000h〜FFFFh をひとつの `@名前` の規則で渡す。SR モードではポート 60h〜67h (読み出し) / 68h〜6Fh (書き込み) で 8KB ごとにバンク (値の上位 4 ビット: 0 内部 RAM、2 外部 RAM、Bh/Ch 拡張 ROM、Dh CG ROM、Eh SYSTEMROM2、Fh SYSTEMROM1)、ビットマップモードで値 0 の窓はグラフィック VRAM (4 ビット/画素)。互換モードでは F0h/F1h/F2h (mkII と同じ値の意味) と CG ROM の窓 (F8h)。レジスタ 0-15 が 60h〜6Fh、16 が C2h、17 が C3h | `sysrom1`, `sysrom2`, `cgrom`, `ram`, `exram` (任意), `cart` (任意: `p6_cartridge` の装置名); in: `sr`, `f0`, `f1`, `f2`, `f3`, `f8`, `cg_on`, `cg_sel`, `bitmap`, `gvram_y`, `gvram_page` |
| `p6sr_video` | PC-6001mkIISR / PC-6601SR の画面 (640x240)。SR モード: テキスト 40/80 桁 x 20/25 行 (2 バイト/文字)、ビットマップ 320x200/204 16 色・640x200/204 4 色 (SR の VRAM 配置、スクロール)。互換モードは `p6_video` を横 2 倍で。レジスタ 0-3 が色レジスタ 40h〜43h | `ram`, `font` (16KB の CG ROM); in: `sr`, `c0`, `c1`, `c8`, `c9`, `scroll_x`, `scroll_y`, と `p6_video` の入力 |
| `fm7_sys` | FM-7 のメインとサブのグルーロジック。レジスタ 0〜5 が FD00h〜FD05h (キー、カセット、IRQ マスクと要因、BREAK / ATTENTION、サブ CPU の HALT / CANCEL / BUSY、Z80 カードの切り替え)、6 が FD0Fh (読むと F-BASIC ROM、書くと RAM)、16〜26 が D400h〜D40Ah (キー、CANCEL の応答、BEEP、ATTENTION、表示・VRAM アクセス・BUSY のフラグ)、29 が D40Dh (読むと INS LED 点灯、書くと消灯)。2.0345ms のタイマー、BEEP 205ms | `timer_us`; in: `key_code`, `key_stb` (変わるたびに新しいキー), `brk`, `mfd` (FDC の割り込み), `ext_irq`, `txrdy`, `rxrdy` (RS-232C カードの 8251。FD02h の bit 5・6 で割り込みを許可), `cmt_in`, `dos` (1: リセットで F-BASIC ROM を切る), `z80card` (1: Z80 カードあり。FD05h bit 0 で CPU を切り替える); out: `main_irq`, `main_firq`, `sub_irq`, `sub_firq`, `sub_halt`, `basic_rom`, `crt_on`, `vram_access`, `beep`, `cmt_out`, `cmt_motor`, `busy`, `ins_led`, `z80` (1: Z80 が動きメインの 6809 は HALT。リセットで 0) |
| `fm7_keyboard` | FM-7 のキーボード (キー番号を SHIFT / CTRL / GRAPH / CAP / カナ で文字コードにする。リピート、BREAK)。キーマップは `[keys]` に ホストのキー名 = FM-7 のキー番号 (fm7_keymap.toml) | `keymap`, `repeat_ms` (700), `repeat_every_ms` (70); out: `code` (9 ビット), `stb`, `brk` |
| `fm7_video` | FM-7 の VRAM (48KB: B / R / G の 3 プレーン) と 640x200 の画面。サブ CPU の 0000h〜BFFFh に `rw = "@名前"` で置く。レジスタ 0 が D40Eh、1 が D40Fh (オフセット。CPU と表示の両方がずれる) | `vram`, `palette`; in: `access_mask` (bit n: プレーン n を CPU から触れない。FD37h bit 2-0), `display_mask` (bit n: プレーン n を表示しない。FD37h bit 6-4) |
| `t77_tape` | XM7 の .t77 のカセットデッキ (レベルと長さの組。単位は 16 メインクロック)。録音はテープの今の位置から上書き | `unit_ns` (8918.6), `label`; in: `motor`, `wdata`; out: `rdata` |
| `kanji_rom` | 漢字 ROM | `region` |
| `beeper` | ビープ音 | `freq`; in: `enable`, `direct` |
| `screen` | 仮想ディスプレイ (レイヤー合成) | 上記参照 |
| `palette` | 色表 | `entries`, `color` |
| `bitplane` | ビットマップ (プレーン / パック) | `region`, `width`, `height`, `stride`, `planes` or `bpp`, `sources` (パックのとき: 各バイトをこれらのオフセットのバイトの OR にする。PC-8001mkIISR の mkII 互換 4 色モード), `palette`, `index`, `transparent`; in: `plane_mask`, `source_mask` (bit n = `sources` の n 番目を使う) |
| `char_display` | キャラクタ画面。`font_planes` を書くとカラーの PCG (プレーン n が色番号の bit n、`transparent` の色番号 (0) は透明)。`font_space` (アドレス空間) にすると `[[map]]` でフォントを差し替えられる (MZ-700 の PCG-700) | `cols`, `rows`, `font` または `font_space`, `chars`, `attrs`, `glyph`, `fg`, `bg`, `palette`, `font_planes`, `transparent` |
| `upd3301_text` | uPD3301 方式のテキスト画面。PC-8801 の 640x200 白黒グラフィックも描く (各ドットはその位置の文字のアトリビュート色) | `crtc`, `dmac`, `text_space`, `font` または `font_space`, `palette`, `gfx_region`, `gfx_planes`, `gfx_planes320` (320x200 版のプレーン: 1 ライン 40 バイト、ドットは横 2 倍。PC-8001mkIISR の 6 プレーンのアトリビュートグラフィック), `gfx_palette` (ドットの色をこのパレットから。無ければ `palette`); in: `cols80`, `mono`, `text_on`, `gfx_on`, `gfx_mask`, `gfx320` (`gfx_planes320` を使う), `gfx_over` (ドットを文字の上に) |
| `video_timing` | 同期タイミング | `hblank` (水平帰線の割合); in: `line_hz`, `lines`, `vblank_lines`, `hblank_permille` (帰線の割合を式で、千分率); out: `vblank`, `hblank` |
| `blank_wait` | 水平帰線の間だけ触れるメモリ (`[[map]]` の `hold` に指定。表示中のアクセスは次の帰線開始まで CPU を待たせる) | `clock` (CPU のクロック), `cpu`; in: `hblank`, `line_hz` |
| `line_wait` | 表示がライン先頭から一定の割合だけバスを占有する (`[[space]]` か `[[map]]` の `hold` に指定。その間のアクセスは残りの部分まで CPU を待たせる。帰線中は待たない) | `clock` (CPU のクロック), `cpu`; in: `vrtc`, `line_hz`, `rows` (表示ライン数), `held` (占有する割合、千分率) |
| `vram_snow` | 表示と競合したアクセスのノイズ (`[[map]]` の `hold` に指定し、screen のレイヤーにも置く。表示中のアクセスごとに、そのときのビーム位置に黒い線を描く。帰線中と水平帰線の部分は出ない) | `width` (640), `dots` (線の長さ、8); in: `on`, `vrtc`, `line_hz`, `rows` (表示ライン数), `visible_permille` (1 ラインのうち表示部分の割合、千分率) |
| `pc88_alu` | PC-88 GVRAM ALU (専用ゲートアレイ) | `gvram`; in: `ctrl1`, `ctrl2` |

## キーマップ
`matrix_keyboard` の `keymap` ファイルは、ホストのキー (W3C の `KeyboardEvent.code` 名。
Windows/Linux/Web 共通) をマトリクス位置 `[行, ビット]` に対応付けます。
同時に押す場合は `[[行,ビット], [行,ビット]]`。

### 文字入力 (US 配列など) — `[chars]`
「設定 > キー入力 > 文字」では、ホストのキー配列で打った**文字**をエミュレートする
キーボードで打ち直します。その対応表がキーマップの `[chars]` です。

```toml
[chars]
"@" = "BracketLeft"      # @ は、日本語キーボードで BracketLeft の位置にあるキー
"=" = "Shift+Minus"      # = は SHIFT + (Minus の位置のキー)
'\' = "IntlYen"
```
右辺は `[keys]` にあるキー名です。`Shift+` を付けると SHIFT を押した状態に、付けないと
そのキーを押している間は SHIFT を離した状態にします。たとえば US 配列で Shift+2 を押すと
`@` が届き、PC-8801 には SHIFT なしの @ キーとして伝わります。英字・数字・スペースは
書かなくても位置のまま送られます。X68000 や PC-9801 のようにキーコードを送るキーボード (`x68k_keyboard`・`pc98_keyboard`) では、
キーの前に SHIFT を離す・押すコードを送り、キーを離すとホストの SHIFT の状態に戻します。PC-6001 のようにキーボード側が ASCII を送る機種は、
部品が文字をそのまま受け取るので `[chars]` は要りません。

### 英字の大文字と小文字 — `capitals`
英字は大文字も小文字も同じキーです。押している間だけ英字が大文字になるキーを、キーマップの先頭
(`[keys]` より前) に `capitals = "ShiftLeft"` のように書きます (`[keys]` にあるキー名)。
PC-8001 と MSX は SHIFT、CAPS が機械式のロックでマトリクスの接点になっている PC-8801 は
`"CapsLock"` です。emu-mcp の `type_text` はこれと `[chars]` を見て、文字キーを押す少し前に SHIFT と
CAPS を合わせ、指定どおりの文字を打ちます。打ち終わると元の状態に戻ります。PC-8801 で SHIFT を
使わないのは、N88-BASIC が SHIFT の上下のたびにファンクションキーの表示を描き直し、その間のキーを
取りこぼすからです。MSX の CAPS のようにソフトが覚えているロックで SHIFT の向きが逆になる機種は、
部品の入力 `caps_on` にその状態 (1 = CAPS オン) をつなぎます。X68000 と PC-9801 には要りません:
キーボードの部品が CAPS の状態を見て SHIFT を決めます。
CAPS の無い MZ-700 の英字は、文字キーをそのまま押して出るほう (大文字) になります。ホストのキーボードからの入力には影響しません。

PC-8801 のカーソルキーは上下左右とも独立 (↓ と ← はマトリクス行 A)。PC-8001 のキーボードには
↓ と ← が無いので (SHIFT+↑, SHIFT+→ で代用)、`pc8001_keymap.toml` ではホストの ↓ / ← を
その組み合わせにしています。

### かなと、`[chars]` に無い記号
emu-mcp の `type_text` は、かなと、文字入力の表に無い記号を、画面キーボードの
刻印 (次の節の `label`・`shift`・`kana`・`kana_shift`) から探して打ちます。かなの間だけ、`label_en = "KANA"` の
キーでかな入力にします。`mode = "lock"` なら押したまま、`led` があればランプが変わるまで待ち、どちらも無ければ
`label_en = "ALPHA"` のキーで英数に戻します (MZ-700)。濁点・半濁点は別のキーになり、半角カナも打てます。
ひらがなとカタカナの両方がある機種は、配列ファイルの先頭に、切り替えるキーと、カタカナのときに 1 になる
`lamps` のビットを書きます。

```toml
katakana = { key = "CapsLock", led = 0 }                  # MSX: CAPS が点いていればカタカナ
katakana = { key = "PageDown", shift = true, led = 1 }    # PC-6001: SHIFT + PAGE
```

書かない機種のかなは、その機種がそのキーで出すほうになります。

グラフィック文字 (♠・罫線・ブロック・年月日など) は、同じく配列ファイルの先頭に、ホストのキーと、GRAPH と
一緒に押したときの文字を並べて書きます。画面キーボードには出ません。

```toml
graph = [
  "KeyI ♠  KeyO ♥  Numpad7 ┌  Digit5 年",
]
```

GRAPH キーは刻印が `GRAPH` か `GRPH` のキーです。`mode = "sticky"` なら押したまま、そうでなければ (MZ-700) 1 回
押してから打ち、`label_en = "ALPHA"` のキーで戻します。

## 画面キーボード
`[machine] keyboard` のファイルは、タッチパネル用の画面キーボード (ツールバーの ⌨ キー) の配列です。
キーはホストのキー (キーマップと同じ W3C の名前) を送り、それをキーマップが機種のキーに変えるので、
押される位置はキーマップだけで決まります。配列ファイルは見た目 (並び・刻印・幅) を決めるだけです。

```toml
[[page]]
name = "main"                 # ページの名前 (goto で使う)
rows = [                      # 上の段から。各段はキーの並び
  [{ label = "ESC", key = "Escape" }, { label = "1", shift = "!", key = "Digit1" }, "Q", "W"],
  [{ label = "SHIFT", key = "ShiftLeft", mode = "sticky", w = 2.25 },
   { label = "カナ", label_en = "KANA", key = "KanaMode", mode = "lock" },
   { label = "", key = "Space", w = 5, gap = 0.5 },
   { label = "テンキー", goto = "ten" }],
]
```

| キー | 意味 |
|---|---|
| `label` | 刻印 (`\n` で 2 行) |
| `label_en` | 日本語フォントが無いとき (英語表示) の刻印 |
| `shift` | SHIFT 時の刻印 (左上に小さく。幅の狭いキーでは省略) |
| `kana` / `kana_shift` | かなの刻印 (右下に小さく) と、SHIFT 時のかな (小書きの「ぁ」や「、」など。右上に小さく)。幅の狭いキーと英語表示では省略 |
| `led` | ランプのあるキー: キーボードのランプのビット番号。点いていれば赤く出す。ランプは、デバイスの `lamps` (`x68k_keyboard`・`fm7_keyboard`・`pc98_keyboard`・`x1_sub`・`p6_sub`) と、定義の `[machine] keyboard_lamps` を合わせたもの。押すたびにデバイスやソフトがロックするキー (X1 の CAPS LOCK など) は、`mode = "lock"` でなくこれで状態を見せる |
| `key` | 送るホストのキー。英字・数字 1 文字だけの `"Q"` `"7"` は `KeyQ` `Digit7` を送るキー |
| `w` / `gap` | キーの幅と、キーの前の空き (キー 1 個分を 1 とする) |
| `h` | キーの高さ (段の数、既定 1)。2 なら下の段まで届く (下の段は `gap` で場所を空ける) |
| `w2` | L 字のキー (RETURN): 下の段での幅 (`w` は上の段での幅)。右端はそろい、広いほうに刻印が出る。下の段は `gap` で場所を空ける |
| `mode` | `"sticky"`: 1 回押すと次のキー 1 つの間押されたまま、2 回で固定 (SHIFT・CTRL など)。`"lock"`: 押すたびにロック / 解除 (カナ・CAPS) |
| `goto` | キーを送らず、その名前のページに切り替える。`"pad"` は (その名前のページが無ければ) 組み込みのゲームパッド (方向キーと A・B・SELECT・START。⌨ キーで戻る) |
| `split` | `true` で、キーボードを左右に分けて出すとき (Web 版の横長の画面)、その段の右半分をこのキーから始める。書かなければ、1 の段は 7、Q の段は Y、A の段は H、Z の段は N から右 (送るキーの位置で判断)。それらの無い段は、その線 (無いページはページの中央) に合わせて、キーの間 (空きがあればそこを優先) で分け、線にかかる幅 3 以上のキー (スペース) は 2 つに切って両側に置く |

ページはいちばん大きいページと同じキーの大きさで描かれます (ページを切り替えても高さが変わらない)。
`[[page]]` のほかに `[[wide.page]]` (書式は同じ) を書くと、画面の下に置いてキーが十分な大きさ (幅 26 ポイント以上) に
なる広いウィンドウでは、そちらを出します。カーソルキーやテンキーまで並べたキーボード全体用で、同梱の配列は
`generic_keyboard.toml` のほかどれも持っています (`[[page]]` は同じキーを 1〜2 ページに分けたスマートフォン用)。
読み込み時に、`key` が知らないホストのキーや、存在しないページへの `goto` はエラーになります。
同梱の配列は、どれも最初のページの右端の角 (全体の配列では左下などの空き) に `{ label = "🎮", label_en = "PAD", goto = "pad" }` を置いています。
