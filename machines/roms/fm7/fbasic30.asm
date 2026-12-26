; F-BASIC V3.0 compatible ROM (the main CPU's 8000h-FBFFh), written for this
; emulator.
;
; Not a copy of Fujitsu's ROM: this interpreter follows the behaviour documented in
; the F-BASIC grammar manual, the F-BASIC analysis manual (BIOS requests, work area,
; token values, number formats, the addresses of documented routines) and the FM-7
; system specification. Programs are kept in the real F-BASIC's text format with
; its token values, and numbers in its formats, so BASIC programs saved by one can
; be loaded by the other.
;
; What it has (ROM mode; the disk BASIC is read from a system disk into RAM, see
; fbdisk.asm, and joins in through the hooks below):
;   * the BIOS (JSR [FBFAh], JSR F17Dh, JSR 00DEh with DP = 0) with the documented
;     requests
;   * the command level: line input through the sub system's screen editor, AUTO,
;     LIST, RUN, NEW, CONT, DELETE, RENUM, EDIT
;   * integer, single and double precision and string variables and arrays,
;     the operators and the functions, PRINT USING, ON ERROR / RESUME
;   * the screen and graphics statements through the sub system
;   * cassette SAVE / LOAD / SAVEM / LOADM, OPEN / CLOSE of CAS0: files
;   * for the disk BASIC: file numbers 1-16 on CAS0: or a disk drive, the disk
;     statements (E8h-EDh) and functions (FFh ABh-B3h) through the RAM tables at
;     01F9h-0202h, and the disk files through the table DSKVEC points at
;
; Files: fb_math.inc (arithmetic), fb_core.inc (command level, text, errors),
; fb_expr.inc (expressions, variables, strings), fb_stmt.inc (statements),
; fb_io.inc (screen output, line input, keyboard), fb_bios.inc (the BIOS, the sub
; system, cassette bits, together for copies in RAM), fb_mach.inc (screen, graphics,
; sound, cassette files), fb_words.inc (reserved words).

        cpu 6809
        setdp 0

; ---------------------------------------------------------------- I/O
CASOUT  equ 0FD00h          ; bit 0 cassette out, bit 1 motor
KEYDAT  equ 0FD01h
CASIN   equ 0FD02h          ; bit 7 cassette in / write: IRQ mask
IRQST   equ 0FD03h          ; read: IRQ causes / write: speaker, BEEP
FIRQST  equ 0FD04h          ; bit 0 ATTENTION (0), bit 1 BREAK (0)
SUBCTL  equ 0FD05h          ; read bit 7 BUSY / write bit 7 HALT, bit 6 CANCEL
PSGCMD  equ 0FD0Dh
PSGDAT  equ 0FD0Eh
ROMSEL  equ 0FD0Fh
KANJIA  equ 0FD20h
KANJID  equ 0FD22h
SHARED  equ 0FC80h         ; RAM shared with the sub CPU (while it is halted)

; ---------------------------------------------------------------- work area
; The addresses of the analysis manual's chapter 6 where it documents them.
PREC    equ 015h            ; 0: single precision arithmetic, else double
FAC1T   equ 017h            ; FAC1's type: 2 integer, 3 string, 4 single, 8 double
FAC3    equ 028h            ; a third accumulator (9 bytes)
TXTTAB  equ 033h            ; start of the program text
VARTAB  equ 035h            ; end of the text = start of the simple variables
ARYTAB  equ 03Bh            ; start of the arrays
ARYEND  equ 03Dh            ; end of the arrays = start of free memory
STRBOT  equ 03Fh            ; start of the string area (the stack is below it)
FRETOP  equ 041h            ; highest free byte of the string area
MEMTOP  equ 045h            ; last byte BASIC uses (CLEAR's second parameter - 1)
CURLIN  equ 047h            ; line being run (FFFFh: direct)
OLDLIN  equ 049h            ; CONT: line
OLDTXT  equ 04Dh            ; CONT: text pointer (0: can't continue)
STMADR  equ 04Fh            ; start of the statement being run
DATLIN  equ 051h            ; DATA: line
DATPTR  equ 053h            ; DATA: next item
FAC2T   equ 05Dh            ; FAC2's type
FAC1    equ 074h            ; exponent, mantissa 1-7, sign (00h / FFh), guard
FAC2    equ 082h
AUTOF   equ 09Dh            ; AUTO on
AUTOLN  equ 09Eh            ; AUTO: next line
AUTOST  equ 0A0h            ; AUTO: step
DOTLN   equ 0A6h            ; the "." line (last listed / edited / with an error)
TRACE   equ 0A9h            ; TRON
ERRNUM  equ 0ACh            ; ERR
ERRLIN  equ 0ADh            ; ERL
INERR   equ 0B1h            ; FFh while an ON ERROR routine runs
ERRTXT  equ 0B2h            ; the statement with the error
ONERR   equ 0B4h            ; ON ERROR GOTO line (its address in the text; 0 off)
USEFMT  equ 0B8h            ; number format (3 bytes)
DEVNUM  equ 0BFh            ; logical device of the I/O going on
INPERR  equ 0C0h            ; input error
WIDTH   equ 0C3h            ; columns
PROTECT equ 0D1h            ; protected program
TP      equ 0D9h            ; text pointer
BIOSJ   equ 0DEh            ; JMP F17Dh (the BIOS)
LINEX   equ 0EBh            ; last LINE end point
LINEY   equ 0EDh
SUBBUF  equ 0100h           ; command block for the sub system (+0 as shared RAM)
VSWI3   equ 01D1h           ; interrupt jumps the RAM vectors point at
VSWI2   equ 01D4h
VSWI    equ 01D7h
VNMI    equ 01DAh
VIRQ    equ 01DDh
VFIRQ   equ 01E0h
LPCR    equ 01E3h
FORECOL equ 01E5h           ; character colour
BACKCOL equ 01E6h           ; background colour
UNLIST  equ 01E7h
DEFDEV  equ 01EBh           ; default device: 02h (CAS0:, ROM mode), 80h (0:, DISK)
TBLS    equ 01EFh           ; reserved word tables (01EFh-0216h)
DSKSTN  equ 01F9h           ; disk BASIC statements: how many (0: ROM mode),
DSKSTW  equ 01FAh           ;   their words, their routines (tokens E8h-)
DSKSTJ  equ 01FCh
DSKFNN  equ 01FEh           ; disk BASIC functions: how many, words, routines
DSKFNW  equ 01FFh           ;   (FFh ABh-)
DSKFNJ  equ 0201h
EXECAD  equ 0217h           ; EXEC / DEF USR
USRAD   equ 0219h           ; USR0-USR9
HSTMT   equ 0263h           ; hook called before each statement (RTS)
HMON    equ 0269h
HTERM   equ 0284h
TABSTOP equ 02A2h
CASERR  equ 02D5h           ; CAS0 error (1 checksum, 2 read)
FTYPE   equ 02DBh           ; file type (0 BASIC, 1 data, 2 machine code)
FASCII  equ 02DCh           ; 00 binary, FFh ascii
FNLEN   equ 02DDh           ; file name length
FNAME   equ 02DEh           ; file name (8, spaces)
FDEV    equ 02E6h           ; physical device
RUNFLG  equ 02EEh           ; CF77h: 3 runs what is loaded
LDMFLG  equ 02F0h           ; CF77h: 0 LOADM, else LOAD
LDMOFS  equ 02F1h           ; CF77h: LOADM's offset
LINES   equ 030Dh           ; screen lines
SCRL1   equ 030Eh           ; the scroll area: its first line and its last
SCRL2   equ 030Fh
FKEYDSP equ 0310h           ; function key display
BRKFLG  equ 0313h           ; BREAK pressed
RNDSEED equ 0318h           ; RND (4 bytes)
DEFTBL  equ 031Fh           ; type of A-Z (04 by default)
KBUF    equ 033Ah           ; the tokenized line (259 bytes)
LBUF    equ 043Dh           ; the line typed (256 bytes)
INTCNT  equ 059Ah
USRTOP  equ 059Dh           ; last byte of user RAM - 1
DSKMOD  equ 059Fh           ; nonzero in DISK mode (the EXAS compiler then keeps
                            ; 7100h-7FFFh while it works)
BRCB    equ 05A0h           ; RCB BASIC uses for the BIOS
CONCTL  equ 05A8h           ; console control (bit 0: cursor shown, 1: orders, 5: a
                            ; CR is a CR and an LF; BASIC sends both)
PRTECHO equ 05ACh
MONO    equ 05ADh
PFJUMP  equ 05B1h
SCRNP   equ 05DDh
HTIMER  equ 05DFh           ; hook on the timer IRQ
HKEY    equ 05E2h           ; hook on the key IRQ
CASBUF  equ 05EDh           ; CAS0 buffer (255 bytes)
TRAPS   equ 071Eh           ; the ON ... GOSUB interrupts, 5 bytes each: +0 on, +1
                            ; bit 0 stopped, bit 1 in its routine, +2 it happened,
                            ; +3/4 the routine's line (its address in the text; 0:
                            ; none). PEN, COM0-4, KEY1-10, TIME, INTERVAL
TR_KEY  equ 6               ; the first KEY's number
TR_TIME equ 16
TR_INTV equ 17
NTRAPS  equ 18
TRAPF   equ 05B4h           ; nonzero: an interrupt may be waiting
ATTNP   equ 05B5h           ; nonzero: the sub system asked for ATTENTION
PFINT   equ 05AFh           ; the PF keys that interrupt: 5AFh bit 1 PF10, bit 0 PF9,
                            ; 5B0h bit 7 PF8 .. bit 0 PF1 (the sub system's INTCTL)
KJX     equ 05CAh           ; PRINT@: where the next kanji goes (x, y: 2 each)
KJY     equ 05CCh
AUTORN  equ 05CEh           ; the program the disk BASIC runs at the start (8, 0: none)
MREG    equ 05B7h           ; MON: the registers CC A B DP X Y U PC (12)
MADR    equ 05C3h           ; MON: M's address (2)
MDADR   equ 05C5h           ; MON: D's address (2)
MRI     equ 05C7h           ; MON: a count
MRS     equ 05C8h           ; MON: a register's size
MRP     equ 05C9h           ; MON: a register's place (2)
RTCA    equ 0FD60h          ; FM-7-COMPAT's clock (an RP5C01): the register
RTCD    equ 0FD61h          ; its data (4 bits)
SCRNMK  equ 05B6h           ; SCREEN: what FD37h was given
TCSH    equ 05B3h           ; the sub system's timer control (TC) as last set
IRQMSK  equ 05D7h           ; what FD02h was given by EC14h / EC1Bh / EC20h (F-BASIC
                            ; keeps it at 05D2h, in AUTORN here)
FDEVT   equ 0778h           ; files 0-16: the device (0 closed, 02h CAS0, 80h-83h
                            ; a disk drive); file 0 is LOAD / SAVE's own (here
                            ; where the real ROM keeps its printer's routines)
CURFN   equ 0789h           ; the file the I/O is on
DSKVEC  equ 078Ah           ; the disk BASIC's file routines (0: none), DV_ below
FDRV    equ 078Ch           ; the device of the last file name (as FDEVT)
MAXFN   equ 078Dh           ; the highest file number (16; DISK mode: the files asked)
MAXDRV  equ 078Eh           ; the highest drive number (3; DISK mode: the drives asked - 1)
TEXT    equ 0790h           ; the program text in ROM mode
VCACHE  equ 0FC00h          ; the simple variables found: 16 x 2 entries, by the name's
                            ; first and last characters and length (0: none). Below
                            ; the stack the start-ups use, cleared with the variables

; The disk BASIC's routines, at DSKVEC (each the address of the routine). File
; CURFN (B too); they raise BASIC errors themselves.
DV_OPEN equ 0               ; A = mode (1 I, 2 O, 3 A, 4 R), FDRV, FNAME, FTYPE,
                            ;   FASCII (out); sets FTYPE, FASCII (in)
DV_CLOSE equ 2
DV_GETC equ 4               ; A, carry set at the end; B, X kept
DV_PUTC equ 6               ; A; everything kept
DV_PEEK equ 8               ; the next byte without taking it (carry: the end)
DV_EOF  equ 10              ; A = FFh at the end, else 0
DV_LOF  equ 12              ; D
DV_FILES equ 14             ; FILES on drive FDRV (TP at the rest of the statement)
DV_KILL equ 16              ; KILL, GET, PUT: the statement, TP after the token
DV_GET  equ 18
DV_PUT  equ 20
DV_DROP equ 22              ; forget file B without writing (after an error)
DV_OPFOR equ 24             ; OPEN "file" FOR mode AS [#]n (TP at FOR, the name in
                            ;   FAC1's string): A = n, B = the mode

; BIOS work (shared with the boot ROM)
LASTDRV equ 0FFE0h
HEADS   equ 0FFE1h
MOTORF  equ 0FFE5h
SUBXCH  equ 0FFE6h

; ---------------------------------------------------------------- private work
; Direct page bytes the documentation does not name, and two areas in page 1 and 5.
TMP1    equ 018h            ; 2 bytes each
TMP2    equ 01Ah
TMP3    equ 01Ch
TMP4    equ 01Eh
CNT1    equ 020h
CNT2    equ 021h
TMP5    equ 022h
TMP6    equ 024h
FLAG1   equ 026h
VARADR  equ 031h            ; value address of the last variable found
TEMPPT  equ 037h            ; next free temporary string descriptor
STKSAV  equ 039h            ; S at the start of the statement
TOPSTK  equ 043h            ; S with no FOR / GOSUB frames (the stack's top)
DIMFLG  equ 04Bh            ; looking a name up for DIM
VALTYP  equ 04Ch            ; type of the variable found
FORPNT  equ 055h            ; variable being assigned (2)
LETTYP  equ 057h            ; its type
OPMASK  equ 058h            ; expression: relational operator bits
NEWTXT  equ 059h            ; 2
SUBFLG  equ 05Bh            ; no arrays (FN parameters, FOR variable)
INPFLG  equ 05Ch            ; READ (0) / INPUT (1)
ACC     equ 05Eh            ; 14 bytes: product, also the division's remainder
R       equ 05Eh            ; 9 bytes
Q       equ 067h            ; 8 bytes
MI      equ 06Fh
MJ      equ 070h
EXPT    equ 071h            ; 2: exponent being worked out
MN      equ 073h
FAC1G   equ 07Dh            ; FAC1's guard byte (FAC1+9)
SGNTMP  equ 07Eh
DIGCNT  equ 07Fh
DECEXP  equ 080h            ; 2
FAC2G   equ 08Bh            ; FAC2's guard byte (FAC2+9)
NAMLEN  equ 08Ch
NAME    equ 08Dh            ; 16 characters of a variable's name
COLPOS  equ 0A2h            ; output column of the screen
OUTCNT  equ 0A3h            ; characters waiting to be PUT
PRTPOS  equ 0A4h            ; printer column
NUMTYP  equ 0A5h            ; fin: forced type
DOTSEEN equ 0A8h
EXPSGN  equ 0AAh
EXPVAL  equ 0ABh
OPPREC  equ 0AFh            ; expression: precedence being parsed
FNPAR   equ 0B6h            ; DEF FN: parameter save (2)
SAVTXT  equ 0BBh            ; 2
STRDSC  equ 0BDh            ; 3: a string descriptor being built (len, address)
CASSUM  equ 0C1h            ; cassette block checksum
CASCNT  equ 0C2h
FILEMOD equ 0C4h            ; CAS0: 0 closed, 1 input, 2 output
FILEPOS equ 0C5h            ; CAS0: index in the buffer
FILELEN equ 0C6h            ; CAS0: bytes in the buffer
FILEEOF equ 0C7h            ; CAS0: the end block was read
INPDEV  equ 0C8h            ; device of INPUT# / PRINT# (0: screen)
USINGP  equ 0C9h            ; PRINT USING: format string (len, address)
USINGI  equ 0CCh            ; PRINT USING: position
GX      equ 0CDh            ; graphics: 2 bytes each
GY      equ 0CFh
CHRGET  equ 0D2h            ; F-BASIC's CHRGET in RAM (D2h-DDh, around TP): programs
                            ; borrowing the ROM's statements call it
PSTAT   equ 0E8h            ; PRINT: flags (DEh-E0h is BIOSJ)
NDIG    equ 0E1h            ; fout: digits
XEXP    equ 0E2h            ; fout: decimal exponent (2)
ATNF    equ 025h            ; ATN: what was done to the argument
GCTOP   equ 0EFh            ; garbage collection: top of the strings moved (2)
GCLIM   equ 0F1h            ; strings from here up are done (2)
GCBEST  equ 0F3h            ; descriptor of the highest string below GCLIM (2)
GCBADR  equ 0F5h            ; its address (2)
ARGCNT  equ 0F7h
STKLIM  equ 0F8h            ; 2
LISTQ   equ 0FAh            ; LIST: in quotes / REM
KEYCHR  equ 0FBh            ; key read ahead (0: none)
SAVEPT  equ 0FCh            ; 2
EDITF   equ 0FEh            ; 1: the program was changed (no CONT)

EDCNT   equ 02E7h           ; 2: how many characters a line lists as
RETAD   equ 02E7h           ; CLEAR: where it goes on (2)
STRP    equ 02E9h           ; fout, PRINT USING: 2
RSTK    equ 02EBh           ; a statement called by machine code: its S (0: none)
FBUF    equ 0180h           ; number output (32 bytes)
DIGBUF  equ 01A0h           ; digits (20)
FNSAVE  equ 01B4h           ; DEF FN: the parameter's old value (12)
WRK     equ 01C0h           ; 16 bytes
TEMPST  equ 0540h           ; temporary string descriptors (8 x 3)
TEMPEND equ 0558h
FT1     equ 0558h           ; 8-byte temporaries for the functions
FT2     equ 0560h
FT3     equ 0568h
FT4     equ 0570h
FT5     equ 0578h
CASHDR  equ 0580h           ; cassette header block (20 bytes)
WRK2    equ 0594h           ; 6 bytes

; ---------------------------------------------------------------- tokens
TK_END  equ 80h
TK_FOR  equ 81h
TK_NEXT equ 82h
TK_DATA equ 83h
TK_GO   equ 87h
TK_IF   equ 89h
TK_REM  equ 8Ch
TK_REM2 equ 8Dh             ; '
TK_ELSE equ 8Fh
TK_ON   equ 97h
TK_STOP equ 8Eh
TK_COM  equ 0B1h
TK_KEY  equ 0B2h
TK_LIST equ 0BBh
TK_INTV equ 0CBh
TK_ERROR equ 9Bh
TK_LINE equ 0B6h
TK_PRINT equ 0B9h
TK_TAB  equ 0CCh
TK_TO   equ 0CDh
TK_SUB  equ 0CEh
TK_FN   equ 0CFh
TK_SPC  equ 0D0h
TK_USING equ 0D1h
TK_USR  equ 0D2h
TK_ERL  equ 0D3h
TK_ERR  equ 0D4h
TK_OFF  equ 0D5h
TK_THEN equ 0D6h
TK_NOT  equ 0D7h
TK_STEP equ 0D8h
TK_PLUS equ 0D9h
TK_MINUS equ 0DAh
TK_MUL  equ 0DBh
TK_DIV  equ 0DCh
TK_POW  equ 0DDh
TK_AND  equ 0DEh
TK_OR   equ 0DFh
TK_XOR  equ 0E0h
TK_EQV  equ 0E1h
TK_IMP  equ 0E2h
TK_MOD  equ 0E3h
TK_IDIV equ 0E4h
TK_GT   equ 0E5h
TK_EQ   equ 0E6h
TK_LT   equ 0E7h
TK_WHILE equ 0BEh
TK_DEL  equ 9Eh             ; DELETE
TK_MERGE equ 0ACh
TK_MON  equ 0A2h            ; COMMON is COM (B1h) MON
TK_LOAD equ 0ABh
TK_WEND equ 0BFh
TK_LAST equ 0F3h            ; PLAY: the last statement token
TK_FILES equ 0B0h
TK_GET  equ 0C1h
TK_PUT  equ 0C2h
TK_KILL equ 0CAh
TK_DSK1 equ 0E8h            ; the disk BASIC's statements: E8h-EDh
TK_DSK9 equ 0EDh
FN_DSK1 equ 0ABh            ; the disk BASIC's functions: FFh ABh-B3h
FN_DSK9 equ 0B3h
TK_FUNC equ 0FFh            ; functions: FFh, then 80h-B4h
TK_CON  equ 0FEh            ; a number in the text: FEh, its type, its value
FN_INPUT equ 0A6h
FN_MID  equ 9Eh
FN_TIME equ 0A9h
FN_DATE equ 0AAh
FN_SCREEN equ 0A0h
FN_PEN  equ 9Bh
FN_LAST equ 0B4h

; A sum of addresses the disk BASIC (fbdisk.asm) uses: it changes with the ROM's
; layout, and the boot sector of a system disk made for another build of this ROM
; starts the ROM mode instead.
ROMSTAMP equ (error+chrget+chrgot+frestr+ptrget+frmbyt+getfn2+fopen+fclos1+cgetb+cputb+nxtstt+strtmp+makstr+outdec+s_open+dskst+fdrop0+movfm+movmf+keyin)&0FFFFh

; ---------------------------------------------------------------- layout
        pool 8000h, 0FBF3h
        org 0FBF4h
        fdb ROMSTAMP            ; the disk BASIC's boot sector looks for these
        fcc "FAKE"

; The documented entry points: each jumps to the routine (placed anywhere).
        org 848Bh
        jmp cold                ; cold start (A = 0: ROM mode)
        org 8684h               ; hot start: the carry for the screen's start too
        clra
        tfr a,dp
        orcc #51h
        jmp hot                 ; 8689h (no carry, DP = 0): where EXAS-FM comes back to
                                ; BASIC, what it wrote still on the screen
        org 8656h
        jmp scrini              ; screen settings to the default
        org 86A6h
        jmp tabset              ; TAB stops from TABSTOP
        org 86CCh
        ldx #pfrom              ; the PF keys as at the start (falls into 86CFh)
        jmp pfset               ; 86CFh: the PF keys from X
        org 8DD1h
        jmp error               ; error B
        org 8F1Eh
        jmp fndlin              ; find line D
        org 8F38h
        fcb 86h                 ; (LDA #: skips the CLRA) close files, NEW
        clra
        jmp newent
        org 8F4Bh
        jmp runptr              ; BASIC pointers for RUN
        org 8FE1h
        jmp brkent              ; BREAK (carry set: "Break", clear: "Ready")
        org 9411h
        jmp popf2               ; FAC2 from the stack
        org 93E8h
        jmp pushf               ; FAC1 to the stack
        org 94FDh
        jmp isalpha
        org 9506h
        jmp isdigit
        org 974Ch
        clra                    ; B (unsigned) -> FAC1
        jmp givd                ; D (signed) -> FAC1
        org 9B47h
        jmp crdo2               ; newline unless at column 0
        org 9B50h
        jmp crdo                ; newline
        org 8FD0h
        jmp nxtstt              ; the next statement
        org 9012h               ; statements machine code calls with TP at their
        jsr romst               ; parameters (the EXAS compiler's programs)
        fdb s_run
        org 9BDBh
        jmp strout1             ; print from X+1 to a 0
        org 9C16h
        jmp strout2             ; print B characters from X
        org 9CB8h               ; (the kanji's preparation and end: not needed here)
        rts
        org 9CC3h
        rts
        org 0ABF4h
        jmp monitor
        org 0AC37h
        jmp hexd                ; D in hex
        org 0AC3Dh
        jmp hexa                ; A in hex
        org 0ADDCh
        jmp lpopen              ; HARDC
        org 0B1BAh
        jmp movf2               ; X -> FAC2
        org 0B301h
        jmp movfm               ; X -> FAC1
        org 0B337h
        jmp movmf               ; FAC1 -> X
        org 0B35Fh
        jmp f2to1
        org 0B380h
        jmp f1to2               ; (the analysis manual's address)
        jmp f1to2               ; B383h
        org 0B3E1h
        jmp fcmp
        org 0B461h
        jmp ffix
        org 0B472h
        jmp fint
        org 0B506h
        jmp fin8                ; string at [D9h]+1 -> FAC1, double
        org 0B50Bh
        jmp fin                 ; string at [D9h]+1 -> FAC1
        org 0B615h
        jmp outdec              ; D in decimal (a line number)
        jmp outdec              ; B618h: D unsigned in decimal
        org 0B620h
        jmp fout                ; FAC1 -> string (X)
        org 0B815h
        jmp outdec              ; D unsigned in decimal
        org 0BC74h
        jmp toint
        org 0BCC1h
        jmp fcvt                ; FAC1 to type A
        org 0BCCDh
        jmp todbl
        org 0BCE0h
        jmp tosng
        org 0BDC3h
        jmp fneg
        org 0BDC9h
        jmp fneg                ; (the analysis manual's address)
        org 0C16Fh
        jmp linexp              ; the line at X ([A2h]) as text to 043Dh
        org 0C495h
        jmp upcase
        org 0C63Dh
        jmp runprg              ; run the program
        org 0C730h
        jmp relink              ; the link pointers from [33h]
        org 0C77Bh
        jmp clrrom              ; CLEAR
        org 0C80Ah
        jmp palset
        org 0C8BCh
        jmp scrset
        org 0CD3Eh
        jsr romst
        fdb s_save
        org 0CDD1h
        jmp savbas              ; save the BASIC program
        org 0CE1Bh
        jmp dsavem              ; save machine code
        org 0CE4Bh
        jmp fclosd              ; close file [BFh]
        org 0CE81h
        jmp fclose              ; close every file
        org 0CEDCh
        jmp fopenr
        org 0CEDFh
        jmp fopenw
        org 0CF31h
        jsr romst
        fdb s_load
        org 0CF77h
        jmp dload
        org 0D072h
        jmp inchr               ; character from device [BFh]
        org 0D08Eh
        jmp outchr              ; character A to device [BFh] (the manual's entry)
        org 0D0BEh
        jmp outchr
        org 0D2FCh
        jmp irqh
        org 0ED72h              ; the IRQ hooks' own end: a program's hook at
hkrts:  rts                     ; 05DFh / 05E2h returns or jumps here
        org 0C952h              ; (disks' boot sectors carry JMP C952h as the
        nop                     ; FIRQ jump: both work)
        jmp firqh
        org 0D617h
        jmp lpout1
        org 0D64Ah
        jmp lpcrlf
        org 0D678h
        jmp abortt              ; BREAK test
        org 0D778h
        jmp motron
        org 0D77Bh
        jmp motrof
        org 0D7F7h
        jmp linin2
        org 0D807h
        jmp linin1
        org 0D9A5h
        bra $+2                 ; the printer opened (the manual's entry)
        jmp lpopen              ; D9A7h
        org 0D9D9h
        jmp scrout              ; character A to the screen
        org 0DA6Dh
        jmp locate
        org 0DA8Bh
        jmp scrcls              ; the screen cleared (B as CLS's parameter)
        org 0DAEFh
        jmp cursof
        org 0DAF6h
        jmp curson
        org 0DAF9h
        jmp cnsctl
        org 0DB38h
        jmp beep
        org 0DB3Fh
        jmp beepon
        org 0DB44h
        jmp beepof
        org 0DB49h
        jmp beep                ; a beep for a while
        org 0DB54h
        jmp keyin               ; key, waiting
        org 0DB6Dh
        jmp keyget              ; key or carry set
        org 0DB98h
        jmp keyls1              ; KEY LIST
        org 0E190h
        jmp datday              ; DATE: the day of the year to FAC1
        org 0E2E9h
        jmp clkset              ; the six digits at 02F4h to the clock
        org 0E34Dh
        jmp clkdig              ; the clock to six digits at 02F4h
        org 0E350h
        jmp clkget
        org 0E453h
        rts                     ; (the ATTENTION of a new day: the clock has the date)
        org 0E552h
        jsr romst
        fdb s_circle
        org 0EB77h
        jmp mpage
        org 0EB9Ah
        jsr romst
        fdb s_kill
        org 0EBCFh
        jmp psgset
        org 0EBE5h
        jmp psgini
        org 0EC05h
        jmp sndini              ; sound's initialization (EXEC &HEC05 in DEMO1)
        org 0EC14h              ; the timer's IRQ, as the analysis manual's map:
tmron:  lda IRQMSK              ; on (EC14h)
        ora #04h
        bra irqset
tmroff: lda IRQMSK              ; masked (EC1Bh)
        anda #0FBh
irqset: sta IRQMSK              ; the IRQ mask A (EC20h)
        sta CASIN
        rts
        org 0EC4Dh
        jmp plyini              ; PLAY's buffer and the PSG
        org 0F17Dh
        jmp bios                ; BIOS (the RCB at X)
        org 0FBFAh
        fdb bios                ; JSR [FBFAh]
        fcb 0FFh, 0FFh, 0FFh, 0FFh

        include "fb_core.inc"
        include "fb_expr.inc"
        include "fb_math.inc"
        include "fb_stmt.inc"
        include "fb_io.inc"
        include "fb_bios.inc"
        include "fb_mach.inc"
        include "fb_words.inc"
