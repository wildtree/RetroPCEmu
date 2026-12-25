; FM-7 sub system ROM (the display CPU's D800h-FFFFh), written for this emulator.
;
; Not a copy of Fujitsu's ROM: the code follows the behaviour documented in the FM-7
; user's manual (system specification 2.2, "Display Sub System") and the F-BASIC
; analysis manual (the sub system commands). The font at D800h comes from Misaki
; Gothic and drawn symbols (font8.inc, made by tools/make_fm7_roms.py).
;
; Memory of the sub CPU:
;   0000h-BFFFh  VRAM: blue, red, green planes of 640x200 (80 bytes a row)
;   C000h-C7CFh  console character buffer (80 or 40 bytes a row: in 40 columns
;                C000h-C3E7h, and C400h-C7CFh is left alone: programs put code
;                there with TEST)
;   C7D0h-CF9Fh  console attribute buffer (in 40 columns C7D0h-CBB7h)
;   D000h-D0DFh  work area (some fields where software expects them)
;   D0E0h-D1BFh  stack
;   D1C0h-D2BFh  PAINT's seed stack
;   D2C0h-D35Fh  PF key strings (10 x 16: length, 15 characters)
;   D360h-D37Fh  key buffer
;   D380h-D3FFh  RAM shared with the main CPU: +0 error / READY request,
;                +1 status, +2 command, +3.. parameters and results
;   D400h-D40Fh  I/O
;
; The main CPU halts this CPU, writes a command and lets it go. The command byte
; (D382h) not 0 is a new command: BUSY stays on from the halt until the command is
; done. D380h bit 7 set by the main CPU without a command asks for READY (BUSY off).

        cpu 6809

; ---------------------------------------------------------------- I/O
KEYH    equ 0D400h          ; bit 7: key code bit 8
KEYL    equ 0D401h          ; key code bits 7-0 (clears the key interrupt)
CANACK  equ 0D402h          ; read: acknowledges CANCEL
BEEP    equ 0D403h          ; read: BEEP
ATTN    equ 0D404h          ; read: ATTENTION (FIRQ to the main CPU)
CRTON   equ 0D408h          ; read: display on, write: off
VRAMON  equ 0D409h          ; read: VRAM access on, write: off
BUSYF   equ 0D40Ah          ; read: READY, write: BUSY
INSLED  equ 0D40Dh          ; read: INS LED on, write: off
VOFSH   equ 0D40Eh          ; VRAM offset bits 13-8
VOFSL   equ 0D40Fh          ; VRAM offset bits 7-5

; ---------------------------------------------------------------- shared RAM
SH_ERR  equ 0D380h
SH_STAT equ 0D381h
SH_CMD  equ 0D382h
SH_DAT  equ 0D383h

; ---------------------------------------------------------------- memory
FONT    equ 0D800h
CBUF    equ 0C000h
ABUF    equ 0C7D0h
CBSZ    equ 2000            ; ABUF - CBUF
STACK   equ 0D1C0h
PSTK    equ 0D1C0h          ; PAINT seeds, up to PSTKE
PSTKE   equ 0D2BDh
PFTBL   equ 0D2C0h
KEYBUF  equ 0D360h

; ---------------------------------------------------------------- work area
; What has to last from one command to the next is not kept in D070h-D0CFh nor
; D1C0h-D2BFh: there Fujitsu's monitor has its LINE and PAINT's scratch, and programs
; that draw with code of their own use it too (ZAMA ADVENTURE: a coordinate left in
; D072h was PAUSE, and PUT waited for a key).
ABORT   equ 0D000h          ; CANCEL seen
KEYR    equ 0D001h          ; key buffer read index
KEYW    equ 0D002h          ; key buffer write index
KEYMD   equ 0D003h          ; 0: unbuffered, else type-ahead
TACC    equ 0D00Ah          ; timer registers being changed: the NMI leaves them alone
TC      equ 0D00Bh          ; timer control
T1      equ 0D00Ch          ; clock: hour, minute, second, 20ms
T1I     equ 0D010h          ; alarm time
T2      equ 0D014h          ; 20ms down counter (32 bits)
T2D     equ 0D018h          ; its reload value
CURSR   equ 0D01Ch          ; bit 7: the cursor's blink stopped (CURSTP)
SFCELL  equ 0D01Dh          ; attribute address of the last SF (0: none)
VOFS    equ 0D01Fh          ; VRAM offset (word)
PFIH    equ 0D021h          ; PF keys that interrupt: bit 1 PF10, bit 0 PF9
PFIL    equ 0D022h          ;   bit 7 PF8 .. bit 0 PF1
CCOL    equ 0D023h          ; attribute of the characters written
TABS    equ 0D024h          ; 10 bytes: tab stops, bit 7 of the first = column 0
EKEY    equ 0D034h          ; GET's end key
LFPEND  equ 0D035h          ; GET's line feed, put off until its fields are read
INSMD   equ 0D033h          ; insert mode (GET)
LNC     equ 0D036h          ; columns (as NCOL)
DNL     equ 0D037h          ; lines (as NLIN)
FILLA   equ 0D038h          ; attribute of erased cells (bit 5 set)
VCU     equ 0D039h          ; VRAM bytes a column (word)
VLU     equ 0D03Bh          ; VRAM bytes a line (word)
AREAT   equ 0D03Dh          ; the cursor's mode area: first line
AREAB   equ 0D03Eh          ;   last line
AREAS   equ 0D03Fh          ;   1: scroll mode
OST     equ 0D040h          ; order being read (0: none)
OPAR    equ 0D041h          ; its first parameter
BPY     equ 0D045h          ; the buffer pointer: line, column,
BPX     equ 0D046h
BPAD    equ 0D047h          ;   character address, attribute address,
BAAD    equ 0D049h
BVAD    equ 0D04Bh          ;   VRAM address
MDRG    equ 0D04Dh          ; the cursor's area: first line, last line + 1, 1 scroll / 2 page 1 / 3 page 2
GTTOPC  equ 0D050h          ; the cursor's mode area: first character address
GTBTMC  equ 0D052h          ;   last character address
GTTOPA  equ 0D054h          ;   first attribute address
GTBTMA  equ 0D056h          ;   last attribute address
CY      equ 0D058h          ; cursor row
CX      equ 0D059h          ; cursor column
CBAD    equ 0D05Ah          ; its character address
CAAD    equ 0D05Ch          ; its attribute address
CVAD    equ 0D05Eh          ; its VRAM address

BCOL    equ 0D060h          ; background colour
NCOL    equ 0D061h          ; columns (40 / 80)
NLIN    equ 0D062h          ; lines (20 / 25)
SLIN    equ 0D063h          ; scroll area: first line
NSCR    equ 0D064h          ;   lines
FDSP    equ 0D065h          ; PF keys shown on the last 2 lines
GRMON   equ 0D066h          ; green monochrome (kept only)
CFLG    equ 0D067h          ; console control (CNSCTL)
CHH     equ 0D068h          ; dots a character row (8 / 10)
LINEB   equ 0D069h          ; VRAM bytes a character row (word)
KLOCK   equ 0D06Bh          ; keyboard locked
PAUSE   equ 0D06Ch          ; ESC pressed with the ESC pause on
CURON   equ 0D06Dh          ; cursor drawn
BLINK   equ 0D06Eh          ; NMI ticks for the cursor blink
LASTR   equ 0D06Fh          ; last console line (NL-1, or NL-3 with the PF keys shown)
CVTOP   equ 0D07Dh          ; lines ERSVRM, ERSSUB, ERSBUF erase: first, last + 1
XFDIR   equ 0D087h          ; CONT: 1 more output to XFFN, 2 more input from XFFN
XFFN    equ 0D088h          ; CONT's routine
XST     equ 0D08Ah          ; 6 bytes of state for it
DCX     equ 0D090h          ; drawcell: column, row
DCY     equ 0D091h
DFONT   equ 0D092h
DATR    equ 0D094h
DPL     equ 0D095h
DXM     equ 0D096h
DBASE   equ 0D097h
DCNT    equ 0D098h
CURX    equ 0D099h          ; where the cursor is drawn
CURY    equ 0D09Ah
EDMOD   equ 0D09Bh          ; GET: step of the graphic cursor, scratch
XLA     equ 0D09Ch          ; CONT input: a byte read ahead
XLV     equ 0D09Dh          ;   and whether there is one
BMASK   equ 0D09Eh          ; PAINT: bit n = colour n stops it
GX1     equ 0D0A0h          ; graphics
GY1     equ 0D0A2h
GX2     equ 0D0A4h
GY2     equ 0D0A6h
GCOL    equ 0D0A8h
GFN     equ 0D0A9h
PLOP    equ 0D0AAh          ; 3 bytes: what a pixel does to each plane (0 clear,
                            ; 1 set, 2 invert, 3 nothing)
GDX     equ 0D0ADh          ; line: |dx|, |dy|, error, steps (words)
GDY     equ 0D0AFh
GERR    equ 0D0B1h
GSX     equ 0D0B3h
GSY     equ 0D0B5h
PLOTV   equ 0D0B7h          ; line: the routine that plots a point
TMP     equ 0D0B9h          ; 7 bytes of scratch
LINK    equ 0D0C0h          ; 25 bytes: LNKV if line n continues line n-1 (text ran
LNKV    equ 0A5h            ;   over); anything else, also what a program left, is no
SOPTR   equ 0D0DAh          ; sendout: where the data goes
SOCNT   equ 0D0DCh          ;   bytes so far
SOMAX   equ 0D0DDh          ;   room
HBYTV   equ 0D073h          ; hline: the routine for each byte (A its dots, X the byte)

        setdp 0D0h

; ---------------------------------------------------------------- the font
        org 0D800h
        include "font8.inc"

; ---------------------------------------------------------------- reset
        pool 0E000h, 0FFEFh

; Fujitsu's ROM has some routines at fixed addresses, and software calls them
; (FM-7 user's manual, the sub system's table): here is what they do.
        org 0E000h              ; RESTAR
        jmp reset
        org 0E034h              ; CMDCTL: the command loop
        jmp mainlp

        org auto
reset:  orcc #50h
        lds #STACK
        lbsr dpd0
        ldx #0D000h             ; work area, PF keys, key buffer
.clr:   clr ,x+
        cmpx #0D380h
        bne .clr
        clr SH_CMD
        clr SH_ERR
        lda #23h                ; auto LF, orders, cursor
        sta CFLG
        lda #07h
        sta CCOL
        lda #27h
        sta FILLA
        lda #1                  ; type-ahead
        sta KEYMD
        ldx #TABS               ; a tab stop every 8 columns
        lda #80h
.tab:   sta ,x+
        cmpx #TABS+10
        bne .tab
        lbsr condef             ; 80 x 25, cleared
        lda CRTON
        andcc #0AFh
        lbra mainlp

        org 0E077h              ; the commands' addresses, by number
cmdtab: fdb badcmd,  init,    erase,   put,     get,     getc,    gcblk1,  pcblk1
        fdb gcblk2,  pcblk2,  gbadr,   tabset,  cnsctl,  erase2,  badcmd,  badcmd
        fdb badcmd,  badcmd,  badcmd,  badcmd,  badcmd,  line,    chain,   point
        fdb paint,   symbol,  ccolor,  ggblk1,  pgblk1,  ggblk2,  pgblk2,  gcurs
        fdb cline,   badcmd,  badcmd,  badcmd,  badcmd,  badcmd,  badcmd,  badcmd
        fdb badcmd,  inkey,   defpf,   getpf,   intctl,  badcmd,  badcmd,  badcmd
        fdb badcmd,  badcmd,  badcmd,  badcmd,  badcmd,  badcmd,  badcmd,  badcmd
        fdb badcmd,  badcmd,  badcmd,  badcmd,  badcmd,  setime,  getime,  test

        org 0E25Eh              ; ERSALL: the whole screen cleared
        jmp clsall

        org 0EDE3h              ; CUROFF: the cursor is not shown
        jmp curdis
        org 0E50Bh              ; BITEXT: bits 3-0 of A each doubled into B
bitext: lsra                    ; (A is shifted right 4)
        rorb
        asrb
        lsra
        rorb
        asrb
        lsra
        rorb
        asrb
        lsra
        rorb
        asrb
        rts

; KEYGET waits for a key; KEYIN waits when A is not 0. A = the key with Z
; clear, or 0 with Z set.
        org 0FD6Eh              ; KEYGET
keyin:  bra .get
        bra .in                 ; FD70h KEYIN
        bra .in
        bra .in
        bra .in                 ; FD76h KEYIN0
.get:   lda #1
.in:    pshs b
.w:     lbsr keyget
        bcc .k
        tsta
        bne .w
        puls b
        clra
        rts
.k:     tfr b,a
        puls b
        andcc #0FBh
        rts
        org 0FD9Eh              ; empty the key buffer (what was typed ahead is
        pshs cc,a               ; dropped; DP not used)
        orcc #50h
        lda KEYW
        sta KEYR
        puls cc,a,pc
        org 0FE61h              ; PFINT: what INTCTL does
        jmp intctl

        org auto
; CUROFF (EDE3h): the cursor goes and stays off (CNSCTL's cursor bit cleared)
curdis: pshs cc,a,dp
        lbsr dpd0
        lda CFLG
        anda #0FEh
        sta CFLG
        lbsr curoff
        puls cc,a,dp,pc

; ---------------------------------------------------------------- command loop
        org auto
mainlp: lds #STACK
        bsr dpd0
        clr ABORT
        clr SH_CMD
        lda SH_ERR
        anda #7Fh
        sta SH_ERR
        lda BUSYF               ; READY (no cursor between commands: it shows
.wait:  lda SH_CMD              ; while a command waits for keys)
        bne .cmd
        lda SH_ERR
        bpl .wait
        anda #7Fh               ; READY asked for
        sta SH_ERR
        lda BUSYF
        bra .wait
.cmd:   sta BUSYF               ; BUSY
        lbsr curoff
        clr SH_ERR
        lda SH_CMD
        lbsr docmd
        bra mainlp
; DP = the work area's page (A = 0D0h)
dpd0:   lda #0D0h
        tfr a,dp
        rts

; A = command
        org auto
docmd:  cmpa #64h
        lbeq cont
        cmpa #05h               ; GET's line feed: before anything but GETC
        beq .go
        pshs a
        lbsr lfdo
        puls a
.go:    cmpa #7Fh
        bne .n7f
        jmp SH_DAT              ; machine code in the shared RAM
.n7f:   cmpa #40h
        lbhs badcmd
        clr XFDIR               ; anything but CONT ends a transfer
        ldx #cmdtab
        lsla
        jmp [a,x]

        org auto
badcmd: lda #46h
; A = error code: the command ends here
cmderr: sta SH_ERR
        lbra mainlp

; While a command waits for keys: blink the cursor.
        org auto
idle:   tst CURSR
        bmi .r
        lda BLINK
        cmpa #16
        blo .r
        clr BLINK
        lda CFLG
        bita #01h
        beq .r
        tst CURON
        lbeq curon
        lbra curoff
.r:     rts

; ---------------------------------------------------------------- interrupts
        org auto
; NMI every 20ms: the cursor blink and the timer.
nmi:    lbsr dpd0
        inc BLINK
        tst TACC
        bne .r
        lbsr timer
.r:     rti

        org auto
; FIRQ: a key (the main CPU lets the sub CPU have the keyboard).
firq:   pshs d,x,u,dp
        lbsr dpd0
        lda KEYH
        ldb KEYL
        tsta
        bmi .pf
        tst KLOCK
        bne .out
        cmpb #1Bh
        bne .put
        lda CFLG
        bita #10h
        beq .put
        inc PAUSE               ; ESC pauses the output
        bra .out
.put:   lbsr keyput
.out:   puls d,x,u,dp
        rti
.pf:    decb                    ; 0-9
        cmpb #10
        bhs .out
        ldx #bit0
        cmpb #8
        bhs .hi
        lda b,x
        anda PFIL
        bra .chk
.hi:    pshs b
        subb #8
        lda b,x
        puls b
        anda PFIH
.chk:   beq .str
        incb                    ; interrupt: STATUS bits 3-0 = the key's number
        lda SH_STAT
        anda #0F0h
        pshs b
        ora ,s+
        sta SH_STAT
        lda ATTN
        bra .out
.str:   tst KLOCK
        bne .out
        incb                    ; the key's string into the key buffer
        lbsr funadr
        ldb ,x+
        ldu #keypush
        lbsr eachb
        bra .out

        org auto
; IRQ: CANCEL from the main CPU stops GET and GRAPHIC CURSOR.
irq:    lda CANACK
        lda #1
        sta >ABORT
        rti

; RTI for the software interrupts
        org auto
swi:    rti

        include "sub_con.inc"
        include "sub_gfx.inc"
        include "sub_misc.inc"
        include "sub_doc.inc"

; ---------------------------------------------------------------- vectors
        org 0FFF0h
        fdb 0
        fdb swi                 ; SWI3
        fdb swi                 ; SWI2
        fdb firq
        fdb irq
        fdb swi                 ; SWI
        fdb nmi
        fdb reset
