# emu — 部品を組み合わせて作るレトロ PC エミュレータ

マシンを「部品 (デバイス)」と「配線」の定義ファイル (TOML) で記述し、ビルドし直さずに
組み合わせを変えられるエミュレータ基盤です。

| マシン | 定義 | 状態 |
|---|---|---|
| NEC PC-8801FH | `machines/pc8801fh.toml` | N88-BASIC V2.3 起動・入力・グラフィック・OPN 発音を確認 |
| NEC PC-8001 | `machines/pc8001.toml` | N-BASIC 1.1 起動、PC-80S31 からのディスク起動、PCG-8100 (表示・3 和音) を確認。RAM 32KB + 6000h〜7FFFh も RAM (実機と異なる) |
| NEC PC-8001mkII | `machines/pc8001mk2.toml` | N80/N-BASIC 起動・入力・80/40 桁、テープ、320x200 4 色 (固定 3 色 + 選択色) を確認 |
| Sharp MZ-700 | `machines/mz700.toml` | モニタ 1Z-009A 起動・キー入力・起動音・テープ読み込みを確認 |
| NEC PC-6001mkII | `machines/pc6001mk2.toml` | N60 / N60 拡張 / N60m-BASIC 起動、全画面モード、PSG、テープ (.p6/.cas) 読み込み、PC-6031 ディスク (起動・SAVE/LOAD)、拡張 ROM カートリッジ (EXAS コンパイラ、GAME コンパイラ等)、戦士のカートリッジ (XeGrader 体験版) を確認 |

機種の違いは TOML だけです (PC-6001 のサブ CPU のように、機種固有の部品は
`emu-chips` に 1 ファイル足しています)。PC-8001・PC-8001mkII・PC-8801FH は同じディスクユニット
(`machines/parts/pc80s31.toml`) と PCG (`machines/parts/pcg.toml`) を `[[module]]` で
取り込んでいます。

## 構成

```
crates/
  emu-core      基盤: シグナル, 式言語, アドレス空間/バンク切替, I/O, スケジューラ,
                クロックドメイン, 音声ミキサ, 定義ファイルとモジュールの読み込み。GUI 非依存。
  emu-z80       Z80 CPU
  emu-chips     汎用チップ: i8255, i8253, i8251, i8257, uPD3301, uPD765(+D88), uPD1990,
                YM2203, 割込みコントローラ, キーマトリクス, ジョイスティック, 漢字ROM, ビーパー,
                テープ, PCG-8100/8200/8800, PC-6001 サブ CPU・画面,
                画面部品 (screen, palette, bitplane, char_display, upd3301_text, video_timing)
  emu-pc88      PC-88 専用ゲートアレイ (GVRAM ALU) のみ
  emu-modules   全部品を登録したレジストリと、内蔵するマシン定義 (各フロントエンドが共有)
  emu-desktop   Windows / Linux (X11・Wayland) / macOS 用フロントエンド
  emu-web       ブラウザ用フロントエンド (WebAssembly + WebGL, js/glue.js がブラウザ機能の窓口)
machines/       マシン定義とその書式説明 (machines/README.md)
tools/z80dis.py ROM 調査用の簡易逆アセンブラ
```

### 画面の流れ
1. 画面部品 (テキスト・ビットマップ等) が各自の解像度でレイヤーを描く
2. `screen` 部品が TOML の指定どおりに重ね合わせて **仮想ビットマップ** を作る
3. フロントエンドの presenter がそれをウィンドウに合わせて引き伸ばす
   (スムーズ / シャープ / 整数倍、縦横比補正)

### 他の機種への広げ方
* CPU・チップが既存の部品だけで足りる機種 → TOML を書くだけ
* 新しいチップが要る機種 → `emu-chips` などに 1 ファイル追加して登録
  (例: 6809 や 8086 の CPU、PC-98 の GDC)。アドレス空間は 32 ビットまで扱えます。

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
* ROM は、ページの「ファイル → ROM とブラウザ内のファイル」で追加するか、ページにドロップします。
  ブラウザ (IndexedDB) の中だけに保存され、サーバーには送られません。
  サーバー側に置く場合は `data/<マシン名>/ROM/` (デスクトップのデータフォルダと同じ並び) に置きます。
  ROM は著作物なので、自分しか見られないサーバーに限ってください。
* 入れたディスク・テープもブラウザ内に保存され、マシンが書き込んだ内容は数秒ごとに自動で反映されます。
  手元に残すときは各ドライブのメニューの「ダウンロード」を使います。
* 日本語フォントを付けないとメニューは英語になります (`--font` に NotoSansJP や IPAexGothic など、
  再配布できるものを指定します)。
* キー入力の前に、日本語入力 (IME) をオフにしてください。音はページをクリックするかキーを押すと鳴り始めます。
* ゲームパッドは、ブラウザの仕様上、ボタンを一度押すと認識されます。

### GUI

`emu pc8801fh` で起動します (引数なしなら前回のマシン)。メニューはすべて、
読み込んだマシン定義から自動で作られます。
バージョンは `emu --version` で表示され、タイトルバーと「ヘルプ → このソフトについて」にも出ます。

### ROM の置き場所
ROM・ディスク・テープは、プログラムとは別に `<データ置き場>/<機種名>/{ROM,DISK,TAPE,SLOT}`
にまとめます。データ置き場は Windows が `ドキュメント\emu`、Linux が `~/.local/share/emu`
(設定は `~/.config/emu`)、macOS が `~/Library/Application Support/emu` です。
初めて起動したときにフォルダができ、ROM が足りなければその場所を表示します
(「ファイル > ROM・ディスク置き場を開く」でも開けます)。環境変数 `EMU_DATA_DIR` /
`EMU_CONFIG_DIR` で変えられます。機種名は `[machine] name` (例: `PC-8801FH`, `PC-6001mkII`)。

| 機種 | ROM ファイル |
|---|---|
| PC-8801FH | n88.rom, n88_0.rom〜n88_3.rom, n80.rom, kanji1.rom, kanji2.rom, disk.rom |
| PC-8001 | nbasic.rom (N-BASIC 24KB、ディスク起動には Ver 1.1 以降), kanji1.rom (文字フォントに使用), disk.rom |
| PC-8001mkII | pc8001mk2.rom, kanji1.rom, disk.rom |
| MZ-700 | ipl.rom, font.rom |
| PC-6001mkII | BASICROM.62, VOICEROM.62, KANJIROM.62, CGROM60.62, CGROM60m.62 (任意: 内部句の録音 f40.wav〜f44.wav) |

| メニュー | 内容 |
|---|---|
| ファイル | マシンの切り替え (machines/ 内の定義を一覧)、リセット、終了 |
| ディスク | ドライブごとに 開く / 最近使ったファイル / 新しいブランクディスク / 複数ディスク入り D88 の選択 / 書き込み禁止 / 上書き保存 / 名前を付けて保存 / 取り出し |
| テープ | 開く / 新しいテープ (録音) / 再生・停止・録音・巻き戻し / 名前を付けて保存 / 取り出し |
| 設定 | BASIC モード・CPU クロック・モニタ・DIP スイッチ・PCG (※印は変更でリセット)、速度 (等速〜最大)、一時停止、ゲームパッド、キー入力 (文字 / 位置) |
| 表示 | なめらか / くっきり / 整数倍、ウィンドウサイズ、全画面 |

* ファイルをウィンドウにドロップすると、拡張子に合うドライブ/テープに入ります (Shift で 2 台目)。
* 書き込みのあったディスクは、取り出し・マシン切替・終了時に元のファイルへ書き戻します。
  その前に、セッションごとに最初の 1 回だけ `ファイル名.bak` を作ります。
* 設定・最近使ったファイルはマシンごとに保存されます
  (Windows: `%APPDATA%\emu\settings.toml`, Linux: `~/.config/emu/settings.toml`)。
* Ctrl+F12 でウィンドウ全体のスナップショット PNG を設定フォルダに保存します
  (環境変数 `EMU_AUTOSNAP=秒` で自動保存も可能。`EMU_AUTOQUIT=秒` はメニューの「終了」と同じ終了処理を自動で行うテスト用)。
  GUI の動作確認用に、`EMU_TYPE=文字列` (3 秒後からキー入力を再生。`\n` で改行、`` ` `` で 1 秒待つ) と
  `EMU_FAKEPAD=状態@開始:終了,...` (状態は `--pad` と同じ 16 進。仮想のゲームパッドを 1 台足す) 、`EMU_DEBUG_DEVICE=装置名` (その装置の内部状態を 1 秒ごとに標準エラーへ出力。PC-6001mkII の `sub` ならゲーム用キーの値と押下中のキー)、`EMU_FILE_BROWSER=1` (Windows/macOS でもシステムのダイアログの代わりにウィンドウ内のファイル選択を使う) もあります。
* キー割り当てはマシン定義の `[[hotkey]]` で決まります (PC-8801FH: F11 で 4/8MHz、F12 でリセット)。
* カーソルキー: PC-8801 は上下左右とも独立したキー。PC-8001 / PC-8001mkII は ↑ と → しかないので、
  ホストの ↓ / ← は SHIFT+↑ / SHIFT+→ として送ります (`machines/pc8001_keymap.toml`)。
* 時計 (uPD1990/4990): 既定はホストの時計をそのまま読みます (ホストのタイムゾーン)。プログラムが
  時刻を設定すると、その差を保ったまま進みます。定義ファイルで `time_source = "emulated"` にすると、
  起動時のホスト時刻から始めてエミュレーション時間で進みます (一時停止・早送りに連動)。
* **キー入力**: 「文字」はホストのキー配列どおりの文字を送ります (US 配列でも記号がキートップどおり)。
  「位置」は日本語キーボードの配置で対応付けます (ゲーム向き)。日本語配列のホストでは「位置」が既定。
  書き方は `machines/README.md` の `[chars]` を参照。
* **ゲームパッド**: 接続すると、ジョイスティックのある機種 (PC-8801FH, PC-6001mkII) では
  ジョイスティックとして、無い機種や非対応ソフト向けにはキー割り当て (テンキー / カーソル + スペースなど)
  として使えます。Windows/macOS は gilrs、Linux は /dev/input/js* を直接読みます。
  ジョイスティックとして使うときは、ボタンを押すか方向を入れたパッドから順に
  ジョイスティック 1、2 に割り当てます (ホスト側の番号には依存しません)。
  「設定 > ゲームパッド」に接続中のパッド名と割り当て先、いま押されている方向・ボタンが表示されます
  (環境変数 `EMU_PAD_LOG=1` で、マシンに送った状態と接続・切断を、`=2` で gilrs が受け取った生の入力も標準エラーに出力)。
  つないだのに反応しないときは「設定 > ゲームパッド > ゲームパッドを探し直す」。それでも反応せず、
  `EMU_PAD_LOG=2` で押しても何も出ない場合は、OS 側 (Windows なら joy.cpl でも反応しない、など) を
  疑ってください (Windows の再起動で直った例があります)。
* **PCG**: 「設定 > PCG」で PCG-8100 / PCG-8800 (PC-8001mkII では PCG-8200) を取り付けます (PC-8001 は PCG-8100 付きが既定)。
  文字パターンの書き換えと 3 和音の発音に対応。

### テープ
| 機種 | 形式 | 仕組み |
|---|---|---|
| PC-8001 / PC-8801 | `.cmt` (生データ), `.t88` | 8251 経由。ポート 30h のモーター/速度設定に従って 600/1200bps で送る。`CSAVE` / `SAVE "CAS:…"` は録音して `.cmt` で保存 |
| MZ-700 | `.mzt`, `.mzf`, `.m12` | MZ 形式のパルス列を生成して 8255 PC5 へ。モニタの `L` で読み込み。録音は PC1 に書かれるパルス幅を測って MZF に戻す |
| PC-6001mkII | `.p6`, `.cas` | サブ CPU がバイト単位で渡す (600/1200bps)。`CLOAD` で読み込み、`CSAVE` で録音 |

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

**高速読み込み**
* PC-8001 / PC-8801: 「設定 > テープ高速読み込み」(既定: する)。8251 が前のバイトを読み終わるまで
  テープが待つので、データを取りこぼさず CPU の速さで読み込みます。この「待つ」仕組みは
  `.cmt` に記録されていないブロック間の空白の代わりにもなっていて、`MON` → `L` で
  機械語とBASICが続けて入ったテープ (自動ロード) も実時間・高速どちらでも読めます。
* 全機種: 「設定 > テープ動作中は最高速で実行」(既定: オン)。テープが動いている間だけ
  速度制限を外します (MZ-700 と PC-6001 はこちらで速くなります)。

録音のしかた (3 機種共通): 「テープ > 録音」(テープが無ければ「新しいテープ」) を押してから
`CSAVE` / `SAVE "CAS:…"` / モニタのセーブを実行し、「名前を付けて保存」で書き出します。
既存のテープに録音した場合は、取り出し・終了時に元のファイルへ書き戻します (最初に `.bak` を作成)。

コマンドライン:
```
--insert slot=file             メディアを挿入 (slot: fdd0, fdd1, tape)
--set name=value               スイッチ (DIP スイッチやクロック) の初期値
--scale smooth|sharp|integer   表示の引き伸ばし方
--backend x11|wayland          (Linux) 表示系の指定
```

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

### テスト
```
cargo test --release
```
ROM がある機種は、起動して BASIC/モニタが出ること、実行中のクロック切替、
宣言的バンク切替も確認します。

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
* Web: `sh packaging/web/build.sh [--font <フォント>] [--data <ROM フォルダ>] [--zip]` で `dist/web/` ができます
  (上記「Web (ブラウザ)」)。`--zip` を付けると `emu-<版>-web.zip` にもまとめます。
  Windows では Git Bash から実行します。

## 未実装・要確認
* コピープロテクト: D88 にはギャップや CRC が記録されていないため、READ DIAGNOSTIC などで生トラックを
  読む場合は M88 と同じ配置 (ギャップ3 = 32 バイト、CRC 位置は 4Eh) と同じステータス (サイズ違いは
  データ CRC エラー) で返す。Newtron はこれで通る。実ディスク固有のギャップ長などを見るプロテクトは未対応
* PC-8001mkII のグラフィック表示は未検証 (N80-BASIC の描画命令で試せていない)
* uPD3301 の属性ペアの解釈が N88-BASIC と N-BASIC で逆に見える。PC-8801FH では N-BASIC ROM
  選択中 (ポート 31h bit2) だけ切り替えている (`attr_until`)。実機での確認が望ましい
* PCG-8200/8800 の下半分 (00h〜7Fh) 選択 (ポート 3) のビットの意味は推定
* SHIBA88 のゲームパッドのトリガーは、方向を入れている間だけ効く (ゲーム側のコードが方向の入力が
  無いと OPN ポート B のトリガーを読まずに戻るため。エミュレータは押されたトリガーを返している)
* PC-6001mkII: TALK の文字列解析は VOICEROM.62 のプログラムがそのまま行い、uPD7752 の音声合成は cisc 氏の測定モデルに基づく近似。7752 内蔵の内部句 (`TALK "f40."` 〜 `"f44."`) は、PC6001V/PC6001VX と同じ録音ファイル f40.wav〜f44.wav が ROM フォルダにあれば再生し、無ければ無音。戦士のカートリッジ mkII の SCC 音源、RS-232C、プリンタは未対応。
  サブ CPU (i8049) は ROM が無いため動作を模倣している
* メモリウェイト (machines/README.md「ウェイト」)。値は他のエミュレータの実装に合わせたもので、実機で測った
  数値との照合はまだ:
  * PC-6001mkII: PC6001VX のモデル (ポート F3h の M1 / ROM / RAM ウェイト各 1、表示期間中のアクセスに +1)。
    N60m-BASIC のループで約 3 割遅くなる
  * PC-8801FH: CSCP (ePC-8801MA) のモデル。V1H/V2 はほとんど遅くならない (4MHz ではウェイトなし、
    8MHz はメインメモリ +1 で約 2 割)。V1S/N はテキスト DMA が表示ラインごとに CPU を止め (転送 1 バイトに
    4MHz 5.95 / 8MHz 10.58 クロック。CSCP が PC-8801MA2 実機で測った値)、4MHz では M1 +1、表示中の GVRAM
    アクセスは高速描画オフなら +68〜141。DIP の「メモリウェイト」(既定オフ) も選べる。
    V1S/N の 4MHz では Shift を押すとファンクションキー表示の書き換えに 100ms 以上かかり、その間に
    押したキーは取りこぼされる (実機でも同様と思われる)。V1H/V2 の TVRAM での M1 ウェイトは未対応
  * PC-8001 / PC-8001mkII: CSCP のモデル (メモリ読み出し +1、テキスト DMA)。BASIC のループで約 4 割遅くなる
  * MZ-700: CSCP のモデル。表示中に VRAM を触ると次の水平帰線まで WAIT。E008h bit7 で帰線を読める
* ラスタ単位の描画、RS-232C・プリンタ、OPNA
* WSL の Wayland では、WSLg のセッションが別の Linux ユーザーのものだと接続を切られる
  (このとき `--backend x11` で動作)
* Web (WASM) / Android フロントエンド
