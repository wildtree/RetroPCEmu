; F-BASIC: the screen and keyboard (the sub system, the BIOS and the cassette bits
; are in fb_bios.inc)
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
COLASK  equ 0FFh            ; COLPOS may be wrong: POS asks the sub system
OUTBUF  equ 06ECh           ; the screen output waiting for one PUT (4 + 46 bytes,
                            ; up to the ON ... GOSUB table at 071Eh)

; ---------------------------------------------------------------- screen output
        org auto
; A to the screen (D9D9h): kept in SUBBUF for one PUT. All registers kept.
scrout: pshs cc,d,x
        bsr scrput
        cmpa #0Dh
        beq .cr
        cmpa #0Ch
        beq .c0
        cmpa #20h
        lblo ctlpos
        cmpa #7Fh               ; (no character)
        beq .r
        inc COLPOS
        lda COLPOS
        cmpa WIDTH
        blo .r
.c0:    clr COLPOS
.r:     puls cc,d,x,pc
.cr:    lda CONCTL              ; the LF too, unless the sub system adds it
        bita #20h
        bne .c0
        lda #0Ah
        bsr scrput
        bra .c0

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
        fdb 0, 0, 0, 0, 0       ; (the block's size as it was: the others stay put)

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
; Wait for a key (DB54h): BREAK is "Abort"
keyin:  lbsr abortt
        lbsr keyget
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

