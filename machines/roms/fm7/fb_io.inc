; F-BASIC: the sub system, the screen and keyboard, the BIOS, the cassette
; (included by fbasic30.asm).
;
; The sub system (system specification 2.2): the main CPU halts it once it is not
; busy, writes the command block to the shared RAM (FC80h: +0 0, +1 S', +2 the
; command, +3 the data), lets it go and, for an answer, waits until it is not busy,
; halts it again, reads the shared RAM, writes 80h to +0 (no new command) and lets
; it go. BASIC's blocks are built at SUBBUF (0100h).

CASOSH  equ 0E4h            ; what was written to FD00h (bit 0 out, bit 1 motor)
BIOSF   equ 0E5h            ; inside the BIOS
COLCHG  equ 0E6h            ; COLOR changed: the next output starts with SF
OUTBUF  equ 06ECh           ; the screen output waiting for one PUT (4 + 46 bytes,
                            ; up to the ON ... GOSUB table at 071Eh)

; ---------------------------------------------------------------- sub system
        org auto
; Halt the sub system once it is not busy.
subhlt: lda SUBCTL
        bmi subhlt
        lda #80h
        sta SUBCTL
.w:     lda SUBCTL
        bpl .w
        rts

; Send B bytes (1-128) from U to the shared RAM from +0 and let the sub system run
; the command. A, B, X, U kept. The wait for the last command to finish takes the
; interrupts as the caller lets them in (a game's timer music plays on while the
; sub system draws); the shared RAM is written with them off.
subsnd: pshs cc,d,x,u
.w:     lda SUBCTL
        bmi .w
        orcc #50h
        bsr subhlt
        ldx #SHARED
.c:     lda ,u+
        sta ,x+
        decb
        bne .c
        clr SUBCTL
        puls cc,d,x,u,pc

; Wait for the sub system to finish and copy the shared RAM (128 bytes) to SUBBUF.
; Returns A = its error (+0 bits 6-0).
subrcv: pshs cc,b,x,u
.w:     lda SUBCTL              ; (as subsnd)
        bmi .w
        orcc #50h
        bsr subhlt
        ldx #SHARED
        ldu #SUBBUF
        ldb #128
.c:     lda ,x+
        sta ,u+
        decb
        bne .c
        lda #80h
        sta SHARED
        clr SUBCTL
        lda SUBBUF
        anda #7Fh
        puls cc,b,x,u,pc

; Send SUBBUF (B bytes) and wait for the answer in SUBBUF; A = the error.
subcmd: lbsr outfl
subcm2: clr SUBBUF
        clr SUBBUF+1
        ldu #SUBBUF
        bsr subsnd
        bra subrcv

; ---------------------------------------------------------------- screen output
        org auto
; A to the screen (D9D9h): kept in SUBBUF for one PUT. All registers kept.
scrout: pshs cc,d,x
        bsr scrput
        cmpa #0Dh
        beq .c0
        cmpa #0Ch
        beq .c0
        cmpa #0Bh
        beq .c0
        cmpa #08h
        beq .bs
        cmpa #20h
        blo .r
        inc COLPOS
        lda COLPOS
        cmpa WIDTH
        blo .r
.c0:    clr COLPOS
.r:     puls cc,d,x,pc
.bs:    tst COLPOS
        beq .r
        dec COLPOS
        bra .r

; A to the screen without moving COLPOS (the orders' parameters)
scrput: pshs cc,d,x
        tst COLCHG              ; a colour change waits: the SF order first
        beq .p
        clr COLCHG
        lda #11h
        bsr .put
        lda FORECOL
        bsr .put
        lda 1,s
.p:     bsr .put
        puls cc,d,x,pc
.put:   ldb OUTCNT
        cmpb #46
        blo .s
        lbsr outfl
        clrb
.s:     ldx #OUTBUF+4
        sta b,x
        inc OUTCNT
        rts

; Send the characters waiting (PUT). All registers kept.
outfl:  pshs cc,d,x,u
        ldb OUTCNT
        beq .r
        stb OUTBUF+3
        clr OUTBUF
        clr OUTBUF+1
        lda #03h
        sta OUTBUF+2
        addb #4
        ldu #OUTBUF
        lbsr subsnd
        clr OUTCNT
.r:     puls cc,d,x,u,pc

; ---------------------------------------------------------------- line input
        org auto
; The sub system's screen editor: GET with the prompt at X (B bytes, the orders
; included); the line typed goes to LBUF, 0 at the end, X = LBUF. A = the end key
; (0 RETURN, 1 CTRL-C / BREAK, 2 CLS). BREAK sends CANCEL.
getln:  lbsr outfl
        lda #04h
getln2: sta SUBBUF+2
        stb SUBBUF+3
        ldu #SUBBUF+4
        tstb
        beq .snd
.p:     lda ,x+
        sta ,u+
        decb
        bne .p
.snd:   ldb SUBBUF+3
        addb #4
        clr SUBBUF
        clr SUBBUF+1
        ldu #SUBBUF
        lbsr subsnd
.w:     lda SUBCTL              ; BREAK while the operator types: CANCEL
        bpl .done
        lda FIRQST
        bita #02h
        bne .w
        lda #40h
        sta SUBCTL
.w2:    lda FIRQST
        bita #02h
        beq .w2
        bra .w
.done:  lbsr subrcv
        clr COLPOS
        ldx #LBUF
        lda SUBBUF+3
        sta TMP5                ; the end key
        ldb SUBBUF+4
        subb #3
        bls .end
        ldu #SUBBUF+8
        bsr .copy
.more:  lda SUBBUF+1            ; more: CONT
        bpl .end
        lda #64h
        sta SUBBUF+2
        ldb #3
        pshs x
        lbsr subcm2
        puls x
        ldb SUBBUF+3
        beq .end
        ldu #SUBBUF+4
        bsr .copy
        bra .more
.end:   clr ,x
        ldx #LBUF
        lda TMP5
        rts
.copy:  lda ,u+
        cmpx #LBUF+255
        bhs .c1
        sta ,x+
.c1:    decb
        bne .copy
        rts

; Drop the other fields the operator changed (GETC until there is none)
getdrop:
        lbsr outfl
.l:     lda #05h
        sta SUBBUF+2
        clr SUBBUF+3
        ldb #4
        lbsr subcm2
        lda SUBBUF+4
        beq .r
.c:     lda SUBBUF+1            ; its CONT blocks
        bpl .l
        lda #64h
        sta SUBBUF+2
        ldb #3
        lbsr subcm2
        bra .c
.r:     rts

; ---------------------------------------------------------------- keyboard
        org auto
; A key from the sub system's buffer: A = the code, carry set if there is none
; (DB6Dh).
keyget: pshs b,x,u
        clrb
.k:     lda #29h
        sta SUBBUF+2
        stb SUBBUF+3
        ldb #4
        lbsr subcmd
        lda SUBBUF+3
        tst SUBBUF+4
        bne .got
        orcc #01h
        puls b,x,u,pc
.got:   andcc #0FEh
        puls b,x,u,pc

; Wait for a key (DB54h): BREAK is "Abort"
keyin:  lbsr abortt
        bsr keyget
        bcs keyin
        rts

; ---------------------------------------------------------------- BREAK
        org auto
; BREAK held: "Abort" and the command level (D678h)
abortt: pshs a
        lda FIRQST
        bita #02h
        beq .ab
        puls a,pc
.ab:    lda FIRQST              ; until it is let go
        bita #02h
        beq .ab
        lbsr motrof
        clr OUTCNT
        lbsr crdo2
        ldx #msgabo-1
        lbsr strout1
        lbra ready
msgabo: fcc "Abort"
        fcb 0

; The FIRQ (C953h): ATTENTION is read away; BREAK sets BRKFLG and waits to be let
; go (BASIC itself runs with FIRQ masked and looks at FD04h).
firqh:  pshs d
        lda FIRQST
        bita #01h
        bne .b
        sta ATTNP               ; (the sub system may be busy with us: later)
.b:     bita #02h
        bne .r
        inc BRKFLG
.w:     lda FIRQST
        bita #02h
        beq .w
.r:     puls d
        rti

; The sub system's ATTENTION: its STATUS (bits 3-0 a PF key, bit 4 the alarm, bit
; 5 the interval timer) marks the ON ... GOSUB interrupts that are on. Between
; statements only. A kept.
attnh:  pshs d,x
        clr ATTNP
        lbsr subhlt
        ldb SHARED+1
        lda SHARED+1
        anda #80h
        sta SHARED+1
        lda #80h                ; READY asked for, as after a command
        sta SHARED
        clr SUBCTL
        bitb #10h
        beq .t
        lda #TR_TIME
        bsr .hap
.t:     bitb #20h
        beq .k
        lda #TR_INTV
        bsr .hap
.k:     andb #0Fh
        beq .r
        cmpb #10
        bhi .r
        lda #TR_KEY-1
        pshs b
        adda ,s+
        bsr .hap
.r:     puls d,x,pc
.hap:   pshs b
        ldb #5
        mul
        ldx #TRAPS
        leax d,x
        puls b
        tst ,x
        beq .h0
        lda #1
        sta 2,x
        sta TRAPF
.h0:    rts

; The IRQ (D2FCh): its causes are read away (that clears the timer's). The timer
; calls the address in the hook at 05DFh (JMP address: a program started from a
; disk sets only the address, and its hook ends with RTS or JMP ED72h), a key
; (when the main CPU takes the keys) the one at 05E2h; not while the address is
; 0 (RAM never set).
irqh:   lda IRQST               ; (0: that cause)
        bita #04h
        bne .k
        ldx HTIMER+1
        beq .k
        pshs a
        jsr ,x
        puls a
.k:     bita #01h
        bne .r
        ldx HKEY+1
        beq .r
        jsr ,x
.r:     rti

; ---------------------------------------------------------------- BIOS
        org auto
; The BIOS (JSR [FBFAh], JSR F17Dh): X = the request block (RCB), +0 the request.
; Returns RCB+1 = the error (0: none) with the carry set on an error; the other
; registers are kept, CC's E, F and I too.
bios:   pshs u,y,x,dp,d,cc
        orcc #50h
        clra
        tfr a,dp
        inc BIOSF
        ldb ,x
        cmpb #1Bh
        bhi .bad
        cmpb #10h               ; the sub system's requests (10h-14h): the
        blo .go                 ; interrupts as the caller had them (subsnd)
        cmpb #14h
        bhi .go
        lda ,s
        ora #0AFh
        tfr a,cc
.go:    lslb
        ldu #.tab
        jsr [b,u]
.fin:   dec BIOSF
        ldx 4,s
        sta 1,x
        ldb ,s
        andb #0FEh
        tsta
        beq .ok
        orb #01h
.ok:    stb ,s
        puls cc,d,dp,x,y,u,pc
.bad:   lda #01h
        bra .fin
.tab:   fdb bianal, bimotr, bictw, bictr, binone, biprt, binone, binone
        fdb bidsk8, bidsk9, bidska, bizero, bibon, biboff, biprt, biprt
        fdb bisout, bisin, biinp, biinpc, biout, bikey, bikanj, biprt
        fdb bizero, bizero, bizero, bizero

bizero: clra
        rts
binone: lda #0Ah                ; no bubble memory
        rts
biprt:  lda #33h                ; no printer: busy
        rts
bianal: lda #0FFh               ; no A/D converter board
        sta 4,x
        clra
        rts
bimotr: lda 2,x
        inca
        bne .off
        lbsr motron
        clra
        rts
.off:   lbsr motrof
        clra
        rts
bictw:  lda 2,x
        lbsr cwbyte
        clra
        rts
bictr:  lbsr crbyte
        sta 2,x
        clra
        rts
bidsk8: jmp 0FE02h
bidsk9: jmp 0FE05h
bidska: jmp 0FE08h
bibon:  lda #81h                ; speaker on, the tone on
        sta IRQST
        clra
        rts
biboff: lda #01h
        sta IRQST
        clra
        rts

        org auto
; SUBOUT: +2 the data, +4 its length (1-128), from the shared RAM's +0
bisout: lbsr outfl
        ldd 4,x
        beq .bad
        cmpd #128
        bhi .bad
        ldu 2,x
        lbsr subsnd
        clra
        rts
.bad:   lda #01h
        rts

; SUBIN: as SUBOUT, then the shared RAM (+6: up to that many bytes) to the data
bisin:  bsr bisout
        tsta
        bne .r
        pshs x
        lbsr subrcv
        puls x
        pshs a
        ldd 6,x
        beq .e
        cmpd #128
        bls .n
        ldb #128
.n:     ldy #SUBBUF
        ldu 2,x
.c:     lda ,y+
        sta ,u+
        decb
        bne .c
.e:     puls a
.r:     rts

        org auto
; INPUT / INPUTC: +2 the data (the prompt, then the answer), +4 the prompt's
; length (then the answer's), +6 the buffer's length. The answer: the end key,
; 12h, X, Y, the characters.
biinp:  lda #04h
        bra biin
biinpc: lda #05h
biin:   pshs a
        lbsr outfl
        lda 5,x
        cmpa #124
        bls .l
        lda #124
.l:     sta SUBBUF+3
        puls a
        sta SUBBUF+2
        ldu 2,x
        ldy #SUBBUF+4
        ldb SUBBUF+3
        beq .s
.p:     lda ,u+
        sta ,y+
        decb
        bne .p
.s:     ldb SUBBUF+3
        addb #4
        pshs x
        lbsr subcm2
        puls x
        ldu 2,x                 ; the answer
        lda SUBBUF+3
        sta ,u+
        ldd #1
        std 4,x
        ldb SUBBUF+4
        ldy #SUBBUF+5
.blk:   tstb
        beq .more
.c:     pshs b
        ldd 4,x
        cmpd 6,x
        puls b
        bhs .ovf
        lda ,y+
        sta ,u+
        pshs b
        ldd 4,x
        addd #1
        std 4,x
        puls b
        decb
        bne .c
.more:  lda SUBBUF+1
        bpl .ok
        lda #64h
        sta SUBBUF+2
        ldb #3
        pshs x,u
        lbsr subcm2
        puls x,u
        ldb SUBBUF+3
        ldy #SUBBUF+4
        bra .blk
.ok:    clra
        rts
.ovf:   lda #4Fh
        rts

        org auto
; OUTPUT: +2 the characters (orders too), +4 their count
biout:  lbsr outfl
        ldu 2,x
        ldd 4,x
        std TMP4
.blk:   ldd TMP4
        beq .ok
        cmpd #120
        bls .n
        ldd #120
.n:     stb SUBBUF+3
        pshs b
        ldd TMP4
        subb ,s
        sbca #0
        std TMP4
        puls b
        ldy #SUBBUF+4
.c:     lda ,u+
        sta ,y+
        decb
        bne .c
        lda #03h
        sta SUBBUF+2
        ldb SUBBUF+3
        addb #4
        clr SUBBUF
        clr SUBBUF+1
        pshs u
        ldu #SUBBUF
        lbsr subsnd
        puls u
        bra .blk
.ok:    lbsr subrcv
        rts

; KEYIN: +2 the buffer: the key, then 1 (a key) or 0; +4 = 2
bikey:  lbsr keyget
        ldu 2,x
        ldb #1
        bcc .k
        clra
        clrb
.k:     std ,u
        ldd #2
        std 4,x
        clra
        rts

; KANJIR: +2 a 32-byte buffer, +4 the JIS code: the 16 x 16 pattern (nothing for a
; code the ROM does not have)
bikanj: ldd 4,x
        lbsr kjnum
        ldu 2,x
        bcs .none
        lslb                    ; the number * 16 + row
        rola
        lslb
        rola
        lslb
        rola
        lslb
        rola
        tfr d,y
        ldb #16
.r:     sty KANJIA
        lda KANJID
        sta ,u+
        lda KANJID+1
        sta ,u+
        leay 1,y
        decb
        bne .r
        clra
        rts
.none:  ldb #32
.z:     clr ,u+
        decb
        bne .z
        clra
        rts

        org auto
; JIS code D -> the kanji ROM's character number D (system specification 1.17),
; carry set if the ROM has no such character
kjnum:  cmpb #21h
        blo .no
        cmpb #7Eh
        bhi .no
        std TMP5                ; j1, j2
        lsrb                    ; g = j2 >> 5
        lsrb
        lsrb
        lsrb
        lsrb
        stb CNT1
        cmpa #21h
        blo .no
        cmpa #27h
        bls .sym
        cmpa #30h
        blo .no
        cmpa #4Fh
        bhi .no
        lsra                    ; (g + 1 + 3 * ((j1 >> 4) - 3)) * 200h
        lsra
        lsra
        lsra
        suba #3
        ldb #3
        mul
        addb CNT1
        incb
        lslb
        tfr b,a
        ldb TMP5
        andb #0Fh
        bra .add
.sym:   pshs x                  ; (0, 200h, 100h)[g - 1]
        ldx #.blk-1
        ldb CNT1
        lda b,x
        puls x
        ldb TMP5
        andb #07h
.add:   pshs a                  ; + row * 20h + (j2 & 1Fh)
        lda #20h
        mul
        adda ,s+
        pshs d
        ldb TMP5+1
        andb #1Fh
        clra
        addd ,s++
        andcc #0FEh
        rts
.no:    orcc #01h
        rts
.blk:   fcb 0, 2, 1

; ---------------------------------------------------------------- cassette
; System specification 1.12.4: a bit is one cycle, 2400 Hz for 0 and 1200 Hz for
; 1 (high, then low); a byte is a start bit (0), the bits from bit 0, two stop
; bits (1). The timing is for the 2 MHz clock.
        org auto
motron: lda CASOSH              ; D778h
        ora #02h
        sta CASOSH
        sta CASOUT
        lda MOTORF
        ora #80h
        sta MOTORF
        rts
motrof: lda CASOSH              ; D77Bh
        anda #0FDh
        sta CASOSH
        sta CASOUT
        lda MOTORF
        anda #7Fh
        sta MOTORF
        rts

; Write the byte A. All registers kept.
cwbyte: pshs cc,d,x
        orcc #50h
        clra                    ; the start bit
        bsr cwbit
        lda 1,s
        ldb #8
.b:     pshs d
        anda #01h
        bsr cwbit
        puls d
        lsra
        decb
        bne .b
        lda #1                  ; two stop bits
        bsr cwbit
        lda #1
        bsr cwbit
        puls cc,d,x,pc

; One bit (A bit 0): a cycle of 2400 Hz (0) or 1200 Hz (1)
cwbit:  ldx #47                 ; half a cycle: 416 or 833 cycles
        tsta
        beq .h
        ldx #99
.h:     pshs x
        lda CASOSH
        ora #01h
        sta CASOUT
.d1:    leax -1,x
        bne .d1
        puls x
        anda #0FEh
        sta CASOUT
.d2:    leax -1,x
        bne .d2
        rts

; Read a byte into A (waits for a start bit). BREAK: "Abort" (D678h).
crbyte: pshs b,x
.st:    bsr crbit
        bcs .st
        ldb #8
.b:     pshs b
        bsr crbit
        puls b
        rora
        decb
        bne .b
        puls b,x,pc

; Read a bit into the carry (by the length of its high half)
crbit:  pshs a
.w1:    lda FIRQST
        bita #02h
        beq .brk
        lda CASIN
        bmi .w1
.w2:    lda FIRQST
        bita #02h
        beq .brk
        lda CASIN
        bpl .w2
        ldx #0
.c:     leax 1,x                ; 13 cycles a turn: 0 is about 32, 1 about 64
        lda CASIN
        bmi .c
        cmpx #48                ; the carry = the bit
        bhs .one
        andcc #0FEh
        puls a,pc
.one:   orcc #01h
        puls a,pc
.brk:   lbra abortt
