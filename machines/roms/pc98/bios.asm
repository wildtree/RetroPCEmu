; PC-9801 compatible BIOS for PC-9801VM2-COMPAT (machines/pc9801vm2_compat.toml).
;
; Written for this emulator from the interfaces documented for the PC-9801 (the BIOS
; work area at 0000:0400h-05FFh, the INT 18h / 1Bh / 1Ch calls, the boot from a
; floppy disk); no code from NEC's ROMs. It occupies F8000h-FFFFFh (segment F800h);
; E8000h-F7FFFh (N88-BASIC(86) in a real machine) is empty but for basic.asm, and
; INT 1Eh, which would start ROM BASIC, says so; so does ROM BASIC's own entry at
; E800:0000h / 0002h, where the IPL of an N88-BASIC(86) disk jumps (basic.asm).
;
; Done:
;   reset: the interrupt controllers, timer, DMA, the two GDCs, the line counter,
;     the text screen, the memory switches (in the text VRAM), the work area, the
;     vectors, the start-up beep (2kHz then 1kHz). Checked against NEC's PC-9800 technical data books (key data,
;     the CRT and disk calls, the status codes).
;   INT 09h  keyboard: key status, shift keys, the 16-word key buffer, the eight
;            key tables at FD80:0E00h (normal, SHIFT, CAPS, SHIFT+CAPS, kana,
;            SHIFT+kana, GRPH, CTRL; STOP, COPY and f.1-f.15 with SHIFT / CTRL)
;   INT 18h  keyboard 00h-05h; text 0Ah-14h, 16h-18h, 1Ah, 1Bh; graphics 40h-43h
;   INT 1Bh  floppy disks on the 1MB (DA 90h, 30h / B0h for 1.44MB disks, 10h) and
;            640KB (70h, 50h, F0h) interfaces through the uPD765A and DMA:
;            seek, verify, read, write, read ID, format, sense, recalibrate,
;            initialize; hard disks (00h, 80h): not ready; other commands end
;            normally
;   INT 1Ch  the calendar clock (00h, 01h), the interval timer (02h, 03h)
;   INT 08h  the interval timer's count, calling the user's routine through INT 07h
;   INT 19h / 1Ah  RS-232C and printer: present, do nothing
;   LIO  the graphics library's table at F990:0000h (software copies its entries
;        into INT A0h-AFh itself); every call returns AH = 0 and draws nothing
;   ROM BASIC's entry E800:0000h / 0002h (basic.asm; an N88-BASIC(86) disk's IPL
;     jumps there) and INT 1Eh: "ROM BASIC is not available."
;   boot: the first drive with a readable disk: 1024 bytes of track 0 to 1FC0:0000h
;     (1MB / 640KB disks), or 512 bytes to 1FE0:0000h (1.44MB disks: 512-byte
;     sectors), DISK_BOOT (0584h) = its DA/UA, then a jump there
; Not done: the graphics drawing calls (INT 18h 45h-4Ah, LIO), the CRT's 20-line row
; raster table for 200-line monitors, the hard disk, the RS-232C, the printer.

        cpu     v30

BIOSSEG         equ 0F800h
KEYSEG          equ 0FD80h      ; the key tables are at FD80:0E00h, as software expects
TVRAM           equ 0A000h

; ------------------------------------------------------------ work area (segment 0)
EXPMMSZ         equ 0401h
SYS_TYPE        equ 0480h
BIOS_FLAG3      equ 0481h
F2HD_MODE       equ 0493h
BIOS_FLAG0      equ 0500h
BIOS_FLAG1      equ 0501h
KB_BUF          equ 0502h
KB_BUF_END      equ 0522h
KB_SHIFT_TBL    equ 0522h
KB_HEAD         equ 0524h
KB_TAIL         equ 0526h
KB_COUNT        equ 0528h
KB_RETRY        equ 0529h
KB_KY_STS       equ 052Ah
SHIFT_STS       equ 053Ah
CRT_RASTER      equ 053Bh
CRT_STS         equ 053Ch
CRT_CNT         equ 053Dh
CRT_W_VRAMADR   equ 0548h
CRT_W_RASTER    equ 054Ah
PRXCRT          equ 054Ch
PRXDUPD         equ 054Dh
DISK_EQUIP      equ 055Ch
DISK_INTL       equ 055Eh
DISK_INTH       equ 055Fh
DISK_BOOT       equ 0584h
CA_TIM_CNT      equ 058Ah
KB_CODE_OFF     equ 05C6h
KB_CODE_SEG     equ 05C8h
F2DD_MODE       equ 05CAh
F2DD_P          equ 05CCh
F2HD_P          equ 05F8h

; memory switches 1-8: text VRAM A3FE2h + 4 * (n - 1)
MSW1            equ 3FE2h
MSW8            equ 3FFEh       ; the calendar's year (BCD)

KEYTBL          equ 0E00h       ; offset of the key tables in KEYSEG
LIO_AT          equ 1900h       ; F990:0000h, the graphics library (LIO)
KEYTBL_AT       equ 6600h       ; the same place in BIOSSEG (FD80:0E00h = F800:6600h)

; ================================================================== code
        org     0

        db      "PC-9801 compatible BIOS for emu", 0

; ------------------------------------------------------------------ reset
start:
        cli
        cld
        xor     ax, ax
        mov     ss, ax
        mov     sp, 0600h       ; until RAM is cleared: the old work area is the stack
        ; DMA: reset, banks 0, all masked
        out     1Bh, al         ; master clear
        out     21h, al
        out     23h, al
        out     25h, al
        out     27h, al
        mov     al, 40h
        out     11h, al         ; command: (DACK active high on the PC-9801)
        mov     al, 0Fh
        out     1Fh, al         ; mask all
        ; timer: ch 0 interval (stopped), ch 1 the beep (2kHz: 1229 at 2.4576MHz,
        ; 998 at 1.9968MHz), ch 2 RS-232C
        mov     al, 30h
        out     77h, al
        xor     al, al
        out     71h, al
        out     71h, al
        mov     al, 76h
        out     77h, al
        in      al, 42h         ; bit 5: the 8MHz clock
        test    al, 20h
        mov     ax, 1229
        jz      .beep
        mov     ax, 998
.beep:  out     73h, al
        mov     al, ah
        out     73h, al
        mov     al, 0B6h
        out     77h, al
        ; interrupt controllers: master base 08h, slave on IR7, base 10h
        mov     al, 11h
        out     00h, al
        mov     al, 08h
        out     02h, al
        mov     al, 80h
        out     02h, al
        mov     al, 1Dh
        out     02h, al
        mov     al, 11h
        out     08h, al
        mov     al, 10h
        out     0Ah, al
        mov     al, 07h
        out     0Ah, al
        mov     al, 09h
        out     0Ah, al
        mov     al, 0FFh
        out     02h, al
        out     0Ah, al
        ; system port: A, B in, C out (buzzer off: bit 3 = 1)
        mov     al, 92h
        out     37h, al
        mov     al, 07h
        out     37h, al
        ; printer port: A out, B in, C out
        mov     al, 82h
        out     46h, al
        ; clear 00000h-9FFFFh
        xor     ax, ax
        xor     bx, bx
.clr:   mov     es, bx
        xor     di, di
        mov     cx, 8000h
        rep stosw
        add     bx, 1000h
        cmp     bx, 0A000h
        jb      .clr
        mov     ax, 1000h
        mov     ss, ax
        mov     sp, 0FC00h      ; stack up to 1FC00h, below the boot sector
        xor     ax, ax
        mov     ds, ax
        mov     es, ax
        call    set_vectors
        call    init_work
        call    kb_init
        call    crt_init
        call    fdd_init
        call    start_beep
        ; interrupts: keyboard, the slave; on the slave the floppy disks
        mov     al, 7Dh
        out     02h, al
        mov     al, 71h
        out     0Ah, al
        sti
        jmp     boot

; the start-up beep ("pipo"): 2kHz, then 1kHz, 4 frames (about 70ms) each
start_beep:
        in      al, 42h                 ; bit 5: the 8MHz clock
        test    al, 20h
        mov     bx, 1229                ; the 2kHz count
        jz      .c
        mov     bx, 998
.c:     mov     al, 06h                 ; buzzer on (2kHz, as set at reset)
        out     37h, al
        mov     cx, 4
        call    frames
        mov     ax, bx                  ; 1kHz
        shl     ax, 1
        call    .count
        mov     cx, 4
        call    frames
        mov     al, 07h                 ; buzzer off, back to 2kHz
        out     37h, al
        mov     ax, bx
.count: push    ax
        mov     al, 76h                 ; counter 1, mode 3
        out     77h, al
        pop     ax
        out     73h, al
        mov     al, ah
        out     73h, al
        ret

; wait for CX vertical syncs (the text GDC's status bit 5)
frames:
.a:     in      al, 60h
        test    al, 20h
        jnz     .a
.b:     in      al, 60h
        test    al, 20h
        jz      .b
        loop    .a
        ret

; ------------------------------------------------------------------ vectors
set_vectors:
        xor     di, di
        mov     cx, 256
.all:   mov     ax, dummy_iret
        stosw
        mov     ax, BIOSSEG
        stosw
        loop    .all
        mov     si, vec_table
        mov     cx, 32
        xor     di, di
.set:   cs lodsw
        or      ax, ax
        jz      .skip
        mov     [di], ax
.skip:  add     di, 4
        loop    .set
        ret

vec_table:
        dw      dummy_iret, dummy_iret, dummy_iret, dummy_iret      ; 00h-03h
        dw      dummy_iret, dummy_iret, dummy_iret, dummy_iret      ; 04h-07h
        dw      int08, int09, irq_m, irq_m                          ; 08h-0Bh IR0-3
        dw      irq_m, irq_m, irq_m, irq_m                          ; 0Ch-0Fh IR4-7
        dw      irq_s, irq_s, irq_fd, irq_fd                        ; 10h-13h IR8-11
        dw      irq_s, irq_s, irq_s, irq_s                          ; 14h-17h IR12-15
        dw      int18, int19, int1a, int1b                          ; 18h-1Bh
        dw      int1c, dummy_iret, int1e, dummy_iret                ; 1Ch-1Fh

dummy_iret:
        iret

; master IR: EOI
irq_m:  push    ax
        mov     al, 20h
        out     00h, al
        pop     ax
        iret

; slave IR: EOI to both
irq_s:  push    ax
        mov     al, 20h
        out     08h, al
        out     00h, al
        pop     ax
        iret

; the floppy disk interfaces (IR10 640KB, IR11 1MB): note it, EOI. INT 1Bh polls.
irq_fd: push    ax
        push    ds
        xor     ax, ax
        mov     ds, ax
        or      byte [DISK_INTH], 0Fh
        mov     al, 20h
        out     08h, al
        out     00h, al
        pop     ds
        pop     ax
        iret

; ------------------------------------------------------------------ work area
init_work:
        mov     byte [SYS_TYPE], 00h                ; V30
        mov     byte [BIOS_FLAG0], 03h              ; the 1MB floppy interface
        mov     byte [BIOS_FLAG1], 24h | 40h        ; 640KB, V30; bit 7: 8MHz clock
        in      al, 42h
        test    al, 20h
        jz      .clk
        or      byte [BIOS_FLAG1], 80h
.clk:   mov     byte [EXPMMSZ], 0
        mov     byte [CRT_RASTER], 0Fh
        mov     byte [PRXCRT], 4Dh                  ; 16-colour board, colour monitor
        mov     byte [PRXDUPD], 38h
        mov     word [DISK_EQUIP], 0003h            ; drives 0 and 1 on the 1MB interface
        mov     byte [F2HD_MODE], 0FFh
        mov     byte [F2DD_MODE], 0FFh
        mov     word [F2HD_P], fd_param
        mov     word [F2HD_P+2], BIOSSEG
        mov     word [F2DD_P], fd_param
        mov     word [F2DD_P+2], BIOSSEG
        ; memory switches (kept in the text VRAM's attribute area)
        mov     ax, TVRAM
        mov     es, ax
        mov     si, msw_default
        mov     di, MSW1
        mov     cx, 8
.msw:   cs lodsb
        mov     [es:di], al
        add     di, 4
        loop    .msw
        push    ds
        pop     es
        ret

msw_default:
        db      48h, 05h, 04h, 00h, 01h, 00h, 00h, 26h

; sectors per track by N (0-3), for software that reads the parameter pointers
fd_param:
        dw      26, 26, 15, 8

; ================================================================== keyboard
kb_init:
        mov     al, 3Ah
        out     43h, al
        mov     al, 32h
        out     43h, al
        mov     al, 16h
        out     43h, al
        mov     di, KB_BUF
        xor     ax, ax
        mov     cx, 16
        rep stosw
        mov     di, KB_COUNT
        mov     cx, SHIFT_STS + 1 - KB_COUNT
        rep stosb
        mov     word [KB_SHIFT_TBL], KEYTBL
        mov     word [KB_HEAD], KB_BUF
        mov     word [KB_TAIL], KB_BUF
        mov     word [KB_CODE_OFF], KEYTBL
        mov     word [KB_CODE_SEG], KEYSEG
        ret

; INT 09h: a key code from the keyboard (8251 at 41h)
int09:
        push    ax
        push    bx
        push    cx
        push    si
        push    ds
        push    es
        xor     ax, ax
        mov     ds, ax
        in      al, 41h
        mov     ah, al
        and     al, 7Fh
        ; the key status bit
        mov     bl, al
        mov     cl, 3
        shr     bl, cl
        xor     bh, bh
        mov     cl, al
        and     cl, 7
        mov     ch, 1
        shl     ch, cl
        test    ah, 80h
        jnz     .break
        or      [bx+KB_KY_STS], ch
        cmp     al, 70h
        jae     .shift
        call    kb_translate
        cmp     ax, 0FFFFh
        je      .done
        cmp     byte [KB_COUNT], 16
        jae     .done
        mov     si, [KB_TAIL]
        mov     [si], ax
        add     si, 2
        cmp     si, KB_BUF_END
        jb      .tail
        mov     si, KB_BUF
.tail:  mov     [KB_TAIL], si
        inc     byte [KB_COUNT]
        jmp     .done
.shift: call    shift_bit
        or      [SHIFT_STS], cl
        call    kb_table
        jmp     .done
.break: not     ch
        and     [bx+KB_KY_STS], ch
        cmp     al, 70h
        jb      .done
        call    shift_bit
        not     cl
        and     [SHIFT_STS], cl
        call    kb_table
.done:  mov     al, 20h
        out     00h, al
        pop     es
        pop     ds
        pop     si
        pop     cx
        pop     bx
        pop     ax
        iret

; AL = key code 70h-7Fh: CL = its SHIFT_STS bit (0: none)
shift_bit:
        xor     cl, cl
        cmp     al, 70h
        je      .sh
        cmp     al, 7Dh
        je      .sh
        cmp     al, 74h
        ja      .x
        mov     cl, al
        sub     cl, 70h
        mov     ch, cl
        mov     cl, 1
        xchg    cl, ch
        shl     ch, cl
        mov     cl, ch
        ret
.sh:    mov     cl, 01h
.x:     ret

; the key table for the shift state: CTRL, GRPH, else SHIFT / CAPS / kana
kb_table:
        push    ax
        mov     al, [SHIFT_STS]
        mov     ah, 7
        test    al, 10h
        jnz     .set
        mov     ah, 6
        test    al, 08h
        jnz     .set
        mov     ah, al
        and     ah, 7
        cmp     ah, 6
        jb      .set
        sub     ah, 2
.set:   mov     al, 60h
        mul     ah
        add     ax, KEYTBL
        mov     [KB_SHIFT_TBL], ax
        pop     ax
        ret

; AL = key code (make, below 70h): AX = the buffer word, FFFFh for none
kb_translate:
        push    bx
        push    si
        mov     si, KEYSEG
        mov     es, si
        mov     si, [KB_SHIFT_TBL]
        cmp     al, 60h
        jae     .func
        cmp     al, 57h
        jae     .none
        mov     bl, al
        xor     bh, bh
        mov     ah, al
        mov     al, [es:bx+si]
        cmp     ah, 35h
        je      .code
        cmp     ah, 3Eh
        je      .code
        cmp     ah, 51h
        jae     .code
        cmp     al, 0FFh
        je      .none
        jmp     .x
        ; XFER / HOME CLR / NFER / f.11-f.15: the table gives AH, AL = 0
.code:  cmp     al, 0FFh
        je      .none
        mov     ah, al
        xor     al, al
        jmp     .x
        ; STOP, COPY, f.1-f.10 (60h-6Bh): none with GRPH; f.n + 20h with SHIFT,
        ; + 30h with CTRL
.func:  cmp     al, 6Bh
        ja      .none
        mov     ah, al
        xor     al, al
        mov     bl, [SHIFT_STS]
        test    bl, 10h
        jnz     .ctrl
        test    bl, 08h
        jnz     .none
        test    bl, 01h
        jz      .x
        cmp     ah, 62h
        jb      .x
        add     ah, 20h
        jmp     .x
.ctrl:  cmp     ah, 62h
        jb      .x
        add     ah, 30h
        jmp     .x
.none:  mov     ax, 0FFFFh
.x:     pop     si
        pop     bx
        ret

; ================================================================== INT 18h
int18:
        sti
        cld
        push    ds
        push    si
        push    ax
        xor     si, si
        mov     ds, si
        mov     al, ah
        cmp     al, 1Ch
        jb      .low
        sub     al, 40h
        cmp     al, 0Bh
        jae     .none
        add     al, 1Ch
.low:   xor     ah, ah
        shl     ax, 1
        mov     si, ax
        pop     ax
        call    word [cs:si+tbl18]
        pop     si
        pop     ds
        iret
.none:  pop     ax
        pop     si
        pop     ds
        iret

tbl18:  dw      k00, k01, k02, k03, k04, k05, nop18, nop18             ; 00h-07h
        dw      nop18, nop18, c0A, c0B, c0C, c0D, c0E, c0F              ; 08h-0Fh
        dw      c10, c11, c12, c13, c14, nop18, c16, c17                ; 10h-17h
        dw      c18, nop18, c1A, c1B                                    ; 18h-1Bh
        dw      g40, g41, g42, g43, nop18, nop18, nop18, nop18          ; 40h-47h
        dw      nop18, nop18, nop18                                     ; 48h-4Ah

nop18:  ret

; ---- keyboard
; 00h: read a key, waiting for one
k00:    cli
        cmp     byte [KB_COUNT], 0
        jne     kb_pop
        sti
        hlt
        jmp     k00
; take the oldest key (interrupts off): AX
kb_pop: mov     si, [KB_HEAD]
        mov     ax, [si]
        add     si, 2
        cmp     si, KB_BUF_END
        jb      .h
        mov     si, KB_BUF
.h:     mov     [KB_HEAD], si
        dec     byte [KB_COUNT]
        sti
        ret
; 01h: look at the oldest key: BH = 1 and AX, or BH = 0
k01:    cli
        cmp     byte [KB_COUNT], 0
        je      k_none
        mov     si, [KB_HEAD]
        mov     ax, [si]
        mov     bh, 1
        sti
        ret
k_none: mov     bh, 0
        sti
        ret
; 02h: AL = shift status
k02:    mov     al, [SHIFT_STS]
        ret
; 03h: initialize
k03:    push    ax
        push    cx
        push    di
        push    es
        push    ds
        pop     es
        call    kb_init
        pop     es
        pop     di
        pop     cx
        pop     ax
        ret
; 04h: AH = key status group AL
k04:    push    bx
        mov     bl, al
        and     bx, 0Fh
        mov     ah, [bx+KB_KY_STS]
        pop     bx
        ret
; 05h: read a key without waiting: BH = 1 and AX, or BH = 0
k05:    cli
        cmp     byte [KB_COUNT], 0
        je      k_none
        mov     bh, 1
        jmp     kb_pop

; ---- text GDC (60h status / parameter, 62h command)
tcmd:   push    ax
.w:     in      al, 60h
        test    al, 02h
        jnz     .w
        pop     ax
        out     62h, al
        ret
tprm:   push    ax
.w:     in      al, 60h
        test    al, 02h
        jnz     .w
        pop     ax
        out     60h, al
        ret
; CX parameters from CS:SI
tprms:  cs lodsb
        call    tprm
        loop    tprms
        ret
; graphic GDC (A0h / A2h)
gcmd:   push    ax
.w:     in      al, 0A0h
        test    al, 02h
        jnz     .w
        pop     ax
        out     0A2h, al
        ret
gprm:   push    ax
.w:     in      al, 0A0h
        test    al, 02h
        jnz     .w
        pop     ax
        out     0A0h, al
        ret
gprms:  cs lodsb
        call    gprm
        loop    gprms
        ret

; the CRT at reset: 80 x 25, 400 lines, both screens set up, text on
crt_init:
        mov     al, 0Eh                 ; SYNC (display off)
        call    tcmd
        mov     si, sync_text
        mov     cx, 8
        call    tprms
        mov     al, 47h                 ; PITCH 80
        call    tcmd
        mov     al, 80
        call    tprm
        mov     al, 46h                 ; ZOOM 1
        call    tcmd
        xor     al, al
        call    tprm
        mov     al, 4Bh                 ; CSRFORM: 16 lines a row, cursor hidden
        call    tcmd
        mov     si, csr_25
        mov     cx, 3
        call    tprms
        mov     al, 70h                 ; PRAM: area 1 the whole screen
        call    tcmd
        mov     si, pram_text
        mov     cx, 8
        call    tprms
        mov     al, 49h                 ; CSRW 0
        call    tcmd
        xor     al, al
        call    tprm
        call    tprm
        call    tprm
        ; graphic GDC: 640 x 400, 40 words a line, display off
        mov     al, 0Eh
        call    gcmd
        mov     si, sync_graph
        mov     cx, 8
        call    gprms
        mov     al, 47h
        call    gcmd
        mov     al, 40
        call    gprm
        mov     al, 46h
        call    gcmd
        xor     al, al
        call    gprm
        mov     al, 70h
        call    gcmd
        mov     si, pram_graph
        mov     cx, 8
        call    gprms
        mov     al, 0Ch
        call    gcmd
        ; mode flip-flops: attributes = vertical line, colour, 80 columns, 400
        ; lines, no dot access to the CG
        mov     si, mode1_init
        mov     cx, 7
.ff:    cs lodsb
        out     68h, al
        loop    .ff
        xor     al, al                  ; 8 colours (digital palette)
        out     6Ah, al
        mov     al, 37h
        out     0A8h, al
        mov     al, 15h
        out     0AAh, al
        mov     al, 26h
        out     0ACh, al
        mov     al, 04h
        out     0AEh, al
        xor     al, al
        out     0A4h, al
        out     0A6h, al
        mov     al, 0Fh                 ; the line counter: 25 rows of 16 lines
        call    lc_set
        mov     byte [CRT_STS], 80h
        mov     byte [CRT_RASTER], 0Fh
        mov     word [CRT_W_RASTER], 1900h
        mov     word [CRT_W_VRAMADR], 0
        mov     dx, 0E120h               ; clear: spaces, white
        call    c16
        mov     al, 0Dh                 ; START: text on
        call    tcmd
        mov     al, 0Fh                 ; flip-flop 7: display
        out     68h, al
        ret

sync_text:  db  10h, 4Eh, 07h, 25h, 07h, 07h, 90h, 65h
sync_graph: db  02h, 26h, 03h, 11h, 83h, 07h, 90h, 65h
csr_25:     db  0Fh, 00h, 7Bh
pram_text:  db  00h, 00h, 00h, 19h, 00h, 00h, 00h, 00h
pram_graph: db  00h, 00h, 00h, 19h, 00h, 00h, 00h, 00h
mode1_init: db  00h, 02h, 04h, 06h, 08h, 0Ah, 0Ch

; ---- CRT
; 0Ah: mode AL (bit 0: 20 lines, 1: 40 columns, 2: simple graphics, 3: CG dot access)
c0A:    push    ax
        push    cx
        mov     ah, al
        and     al, 0Fh
        or      al, 80h                 ; 400 lines
        mov     [CRT_STS], al
        mov     al, ah                  ; flip-flop 2: 40 columns
        and     al, 02h
        shr     al, 1
        or      al, 04h
        out     68h, al
        mov     al, ah                  ; flip-flop 0: simple graphics
        mov     cl, 2
        shr     al, cl
        and     al, 1
        out     68h, al
        mov     al, ah                  ; flip-flop 5: dot access
        mov     cl, 3
        shr     al, cl
        and     al, 1
        or      al, 0Ah
        out     68h, al
        mov     al, 0Fh                 ; 16 or 20 lines a row
        test    ah, 1
        jz      .r
        mov     al, 13h
.r:     mov     [CRT_RASTER], al
        call    lc_set
        pop     cx
        pop     ax
        push    ax
        xor     al, al
        call    c10
        pop     ax
        ret
; the line counter for rows of AL + 1 lines (0Fh: 16, 13h: 20): the character
; face (16 lines) in the middle, the underline on the last line
lc_set: push    ax
        cmp     al, 13h
        mov     ax, 0F00h               ; PL 00h, BL 0Fh
        jne     .s
        mov     ax, 111Eh               ; PL 1Eh, BL 11h
.s:     out     70h, al
        mov     al, ah
        out     72h, al
        mov     al, 10h                 ; CL: 16 lines
        out     74h, al
        xor     al, al                  ; no smooth scroll
        out     76h, al
        out     78h, al
        out     7Ah, al
        pop     ax
        ret
; 0Bh: AL = mode
c0B:    mov     al, [CRT_STS]
        ret
; 0Ch / 0Dh: text display on / off
c0C:    push    ax
        mov     al, 0Dh
        call    tcmd
        pop     ax
        ret
c0D:    push    ax
        mov     al, 0Ch
        call    tcmd
        pop     ax
        ret
; 0Eh: one display area from byte DX
c0E:    push    ax
        mov     [CRT_W_VRAMADR], dx
        mov     word [CRT_W_RASTER], 1900h
        mov     al, 70h
        call    tcmd
        mov     ax, dx
        shr     ax, 1
        call    tprm
        mov     al, ah
        call    tprm
        xor     al, al
        call    tprm
        mov     al, 19h
        call    tprm
        xor     al, al                  ; area 2: nothing
        call    tprm
        call    tprm
        call    tprm
        call    tprm
        pop     ax
        ret
; 0Fh: DL areas from DH, table at BX:CX (start word as the GDC sees it, rows: a
; word each)
c0F:    push    ax
        push    bx
        push    cx
        push    dx
        push    si
        push    es
        mov     es, bx
        mov     si, cx
        mov     al, dh
        and     al, 3
        shl     al, 1
        shl     al, 1
        or      al, 70h
        call    tcmd
        mov     cl, dl
        xor     ch, ch
        jcxz    .x
.a:     mov     ax, [es:si]
        call    tprm
        mov     al, ah
        call    tprm
        mov     al, [CRT_RASTER]        ; rows x lines a row
        inc     al
        mul     byte [es:si+2]
        mov     bx, ax                  ; lines
        mov     al, bl
        mov     dl, 4
        xchg    cl, dl
        shl     al, cl
        call    tprm
        mov     ax, bx
        shr     ax, cl
        call    tprm
        xchg    cl, dl
        add     si, 4
        loop    .a
.x:     pop     es
        pop     si
        pop     dx
        pop     cx
        pop     bx
        pop     ax
        ret
; 10h: cursor form, AL bit 0 = steady (no blink)
c10:    push    ax
        and     al, 1
        mov     ah, al
        mov     al, 4Bh
        call    tcmd
        mov     al, [CRT_RASTER]
        test    byte [CRT_STS], 40h
        jz      .p
        or      al, 80h
.p:     call    tprm
        mov     al, ah
        ror     al, 1
        ror     al, 1
        ror     al, 1                   ; bit 0 -> bit 5 (SC)
        mov     [CRT_CNT], al
        call    tprm
        mov     al, [CRT_RASTER]        ; cursor bottom = the row's last line
        shl     al, 1
        shl     al, 1
        shl     al, 1
        or      al, 3
        call    tprm
        pop     ax
        ret
; 11h / 12h: cursor shown / hidden
c11:    push    ax
        or      byte [CRT_STS], 40h
        mov     al, 4Bh
        call    tcmd
        mov     al, [CRT_RASTER]
        or      al, 80h
        call    tprm
        pop     ax
        ret
c12:    push    ax
        and     byte [CRT_STS], 0BFh
        mov     al, 4Bh
        call    tcmd
        mov     al, [CRT_RASTER]
        call    tprm
        pop     ax
        ret
; 13h: cursor at byte DX
c13:    push    ax
        mov     al, 49h
        call    tcmd
        mov     ax, dx
        shr     ax, 1
        call    tprm
        mov     al, ah
        call    tprm
        pop     ax
        ret
; 14h: the pattern of character DX into BX:CX (a size word, then the bytes)
c14:    push    ax
        push    bx
        push    cx
        push    di
        push    es
        mov     es, bx
        mov     di, cx
        or      dh, dh
        jz      .ank8
        cmp     dh, 80h
        je      .ank16
        mov     al, dl
        out     0A1h, al
        mov     al, dh
        sub     al, 20h
        out     0A3h, al
        cmp     dh, 29h
        jb      .k16
        cmp     dh, 2Bh
        ja      .k16
        mov     ax, 0102h               ; half width: 8 x 16
        stosw
        xor     bl, bl
        mov     cx, 16
.h:     mov     al, bl
        or      al, 20h
        out     0A5h, al
        in      al, 0A9h
        stosb
        inc     bl
        loop    .h
        jmp     .x
.k16:   mov     ax, 0202h
        stosw
        xor     bl, bl
        mov     cx, 16
.k:     mov     al, bl
        or      al, 20h
        out     0A5h, al
        in      al, 0A9h
        stosb
        mov     al, bl
        out     0A5h, al
        in      al, 0A9h
        stosb
        inc     bl
        loop    .k
        jmp     .x
.ank16: mov     ax, 0102h
        stosw
        mov     cx, 16
        mov     bh, 1
        jmp     .ank
.ank8:  mov     ax, 0101h               ; 8 x 8: every other line of the 8 x 16
        stosw
        mov     cx, 8
        mov     bh, 2
.ank:   xor     al, al
        out     0A3h, al
        mov     al, dl
        out     0A1h, al
        xor     bl, bl
.a:     mov     al, bl
        or      al, 20h
        out     0A5h, al
        in      al, 0A9h
        stosb
        add     bl, bh
        loop    .a
.x:     pop     es
        pop     di
        pop     cx
        pop     bx
        pop     ax
        ret
; 16h: fill the text VRAM with character DL, attribute DH
c16:    push    ax
        push    cx
        push    di
        push    es
        mov     ax, TVRAM
        mov     es, ax
        xor     di, di
        mov     al, dl
        xor     ah, ah
        mov     cx, 1000h
        rep stosw
        mov     di, 2000h               ; attributes (the odd bytes 0), up to the
        mov     al, dh                  ; memory switches
        xor     ah, ah
        mov     cx, 0FF0h
        rep stosw
        pop     es
        pop     di
        pop     cx
        pop     ax
        ret
; 17h / 18h: the beep on / off
c17:    push    ax
        mov     al, 06h
        out     37h, al
        pop     ax
        ret
c18:    push    ax
        mov     al, 07h
        out     37h, al
        pop     ax
        ret
; 1Ah: user character DX (rows 76h, 77h) from BX:CX+2 (left, right per line)
c1A:    push    ax
        push    bx
        push    cx
        push    si
        push    ds
        mov     al, dh
        and     al, 7Eh
        cmp     al, 76h
        jne     .x
        mov     al, dl
        out     0A1h, al
        mov     al, dh
        sub     al, 20h
        out     0A3h, al
        mov     ds, bx
        mov     si, cx
        add     si, 2
        xor     bl, bl
        mov     cx, 16
.l:     mov     al, bl
        or      al, 20h
        out     0A5h, al
        lodsb
        out     0A9h, al
        mov     al, bl
        out     0A5h, al
        lodsb
        out     0A9h, al
        inc     bl
        loop    .l
.x:     pop     ds
        pop     si
        pop     cx
        pop     bx
        pop     ax
        ret
; 1Bh: CG dot access off / on (AL)
c1B:    push    ax
        and     al, 1
        or      al, 0Ah
        out     68h, al
        pop     ax
        ret
; ---- graphics
g40:    push    ax
        mov     al, 0Dh
        call    gcmd
        pop     ax
        ret
g41:    push    ax
        mov     al, 0Ch
        call    gcmd
        pop     ax
        ret
; 42h: CH bits 7-6: 11 = ALL (400 lines), 10 = LOWER (200 lines from 0), 01 =
; UPPER (200 lines from byte 16000);
; bit 4: the page shown; bit 5: monochrome
g42:    push    ax
        push    cx
        mov     al, ch
        mov     cl, 4
        shr     al, cl
        and     al, 1
        out     0A4h, al
        mov     al, ch
        and     al, 20h
        mov     cl, 5
        shr     al, cl
        or      al, 02h
        out     68h, al
        mov     al, 70h
        call    gcmd
        mov     al, ch
        and     al, 0C0h
        cmp     al, 0C0h
        je      .all
        xor     cx, cx                  ; 80h: LOWER, from 0
        cmp     al, 40h
        jne     .area
        mov     cx, 1F40h               ; 40h: UPPER, from line 200 (8000 words)
.area:  mov     al, 09h                 ; 200 lines (the odd lines blank)
        out     68h, al
        mov     al, cl                  ; area 1: 200 lines from CX
        call    gprm
        mov     al, ch
        call    gprm
        mov     al, 80h
        call    gprm
        mov     al, 0Ch
        call    gprm
        mov     al, 01h                 ; each line twice (CSRFORM: 2 lines a row)
        jmp     .form
.all:   mov     al, 08h                 ; 400 lines
        out     68h, al
        xor     al, al
        call    gprm
        call    gprm
        call    gprm
        mov     al, 19h
        call    gprm
        xor     al, al
.form:  push    ax
        mov     al, 4Bh                 ; CSRFORM
        call    gcmd
        pop     ax
        call    gprm
        xor     al, al
        call    gprm
        call    gprm
.x:     pop     cx
        pop     ax
        ret
; 43h: the digital palette from the caller's DS:BX+4: 4 bytes, two colours each
g43:    push    ds
        push    si
        mov     si, sp
        mov     ds, [ss:si+8]           ; saved si, ds, return, int18's si, caller's ds
        call    pal_out
        pop     si
        pop     ds
        ret
; DS:BX+4: c6c7 c4c5 c2c3 c0c1 -> the four ports
pal_out:
        push    ax
        push    cx
        mov     cl, 4
        mov     al, [bx+6]              ; c2 c3
        and     al, 0Fh                 ; c3
        shl     al, cl
        mov     ah, [bx+4]              ; c6 c7
        and     ah, 0Fh                 ; c7
        or      al, ah
        out     0A8h, al
        mov     al, [bx+7]              ; c0 c1
        and     al, 0Fh                 ; c1
        shl     al, cl
        mov     ah, [bx+5]              ; c4 c5
        and     ah, 0Fh                 ; c5
        or      al, ah
        out     0AAh, al
        mov     al, [bx+6]
        and     al, 0F0h                ; c2
        mov     ah, [bx+4]
        shr     ah, cl                  ; c6
        or      al, ah
        out     0ACh, al
        mov     al, [bx+7]
        and     al, 0F0h                ; c0
        mov     ah, [bx+5]
        shr     ah, cl                  ; c4
        or      al, ah
        out     0AEh, al
        pop     cx
        pop     ax
        ret

; ================================================================== INT 1Bh
; frame (BP after the pushes): saved ES DS BP DI SI DX CX BX, then IP CS FLAGS
F_DX            equ 10
F_CX            equ 12
F_FLAGS         equ 20
; locals (below BP)
L_AX            equ -2              ; AH command, AL DA/UA
L_CH            equ -4              ; DMA channel (2 / 3)
L_SPT           equ -6              ; sectors a track
L_SIZE          equ -8              ; bytes a sector
L_C             equ -10
L_H             equ -12
L_R             equ -14
L_N             equ -16
L_BYTES         equ -18
L_HU            equ -20             ; head << 2 | unit
L_MF            equ -22             ; 40h: MFM
L_ST            equ -32             ; the FDC's result bytes (8)

int1b:
        sti
        cld
        push    bx
        push    cx
        push    dx
        push    si
        push    di
        push    bp
        push    ds
        push    es
        mov     di, bp              ; the buffer: ES:DI
        mov     bp, sp
        sub     sp, 32
        mov     [bp+L_AX], ax
        mov     [bp+L_BYTES], bx
        xor     bx, bx
        mov     bl, cl
        mov     [bp+L_C], bx
        mov     bl, dh
        and     bl, 1
        mov     [bp+L_H], bx
        mov     bl, dl
        mov     [bp+L_R], bx
        mov     bl, ch
        and     bl, 7
        mov     [bp+L_N], bx
        mov     cl, bl
        mov     bx, 128
        shl     bx, cl
        mov     [bp+L_SIZE], bx
        mov     bx, ax
        and     bx, 4000h
        mov     bl, bh
        xor     bh, bh
        mov     [bp+L_MF], bx
        ; the interface
        mov     bl, al
        and     bl, 0F0h
        mov     ah, 2               ; BEh: 1MB
        mov     bh, 2               ; DMA channel 2
        cmp     bl, 90h
        je      .if
        cmp     bl, 30h
        je      .if
        cmp     bl, 0B0h
        je      .if
        cmp     bl, 10h
        je      .if
        xor     ah, ah              ; 640KB, DMA channel 3
        mov     bh, 3
        cmp     bl, 70h
        je      .if
        cmp     bl, 50h
        je      .if
        cmp     bl, 0F0h
        je      .if
        mov     ah, 60h             ; hard disks and the rest: not ready
        cmp     bl, 00h
        je      .ret
        cmp     bl, 80h
        je      .ret
        mov     ah, 40h
        jmp     .ret
.if:    mov     al, ah
        out     0BEh, al
        mov     bl, bh
        xor     bh, bh
        mov     [bp+L_CH], bx
        mov     al, 18h             ; motor on, DMA
        out     94h, al
        ; sectors a track
        mov     bx, [bp+L_N]
        shl     bx, 1
        mov     ax, [bp+L_AX]
        and     al, 0F0h
        mov     si, spt_1m
        cmp     al, 30h
        je      .s144
        cmp     al, 0B0h
        jne     .s
.s144:  mov     si, spt_144
        jmp     .s1
.s:     test    byte [bp+L_CH], 1
        jz      .s1
        mov     si, spt_640
.s1:    mov     ax, [cs:bx+si]
        mov     [bp+L_SPT], ax
        call    set_hu
        ; the command
        mov     al, [bp+L_AX+1]
        and     al, 0Fh
        cmp     al, 03h
        je      .ok
        cmp     al, 0Eh
        je      .ok
        cmp     al, 04h
        je      .sense
        cmp     al, 07h
        je      .recal
        cmp     al, 00h
        je      .seek
        cmp     al, 0Ah
        je      .readid
        cmp     al, 0Dh
        je      .format
        cmp     al, 06h
        je      .rw
        cmp     al, 02h
        je      .rw
        cmp     al, 05h
        je      .rw
        cmp     al, 01h
        je      .rw
.ok:    xor     ah, ah                  ; 03h, 0Eh and unknown commands: done
        jmp     .ret
.sense: mov     al, 04h             ; SENSE DRIVE STATUS
        call    fdc_out
        mov     al, [bp+L_HU]
        call    fdc_out
        call    fdc_res
        mov     ah, 60h
        jc      .ret
        mov     al, [bp+L_ST]       ; ST3
        test    al, 20h
        jz      .ret
        mov     ah, 01h             ; double-sided (the 1MB / 640KB drives always)
        test    byte [bp+L_CH], 1
        jz      .s1m
        mov     cl, [bp+L_AX]       ; 640KB: bit 2 = 80 cylinders (F2HD_MODE bit 4 + unit)
        and     cl, 3
        add     cl, 4
        xor     bx, bx
        mov     ds, bx              ; (BX and DS are restored on the way out)
        mov     ch, [F2HD_MODE]
        shr     ch, cl
        test    ch, 1
        jz      .s1m
        or      ah, 04h
.s1m:   test    al, 40h
        jz      .ret
        or      ah, 10h             ; write protected
        jmp     .ret
.recal: call    fdc_recal
        jmp     .ret
.seek:  xor     ah, ah
        test    byte [bp+L_AX+1], 10h
        jz      .ret
        mov     al, [bp+L_C]
        call    fdc_seek
        jmp     .ret
.readid:
        mov     al, [bp+L_C]
        call    fdc_seek
        or      ah, ah
        jnz     .ret
        mov     al, 0Ah
        or      al, [bp+L_MF]
        call    fdc_out
        mov     al, [bp+L_HU]
        call    fdc_out
        call    fdc_res
        mov     ah, 60h
        jc      .ret
        call    fdc_status
        or      ah, ah
        jnz     .ret
        mov     al, [bp+L_ST+3]     ; C H R N -> CL DH DL CH
        mov     [bp+F_CX], al
        mov     al, [bp+L_ST+6]
        mov     [bp+F_CX+1], al
        mov     al, [bp+L_ST+4]
        mov     [bp+F_DX+1], al
        mov     al, [bp+L_ST+5]
        mov     [bp+F_DX], al
        jmp     .ret
.format:
        mov     al, [bp+L_C]
        call    fdc_seek
        or      ah, ah
        jnz     .ret
        mov     cx, [bp+L_SPT]
        shl     cx, 1
        shl     cx, 1
        mov     al, 08h             ; DMA: read memory
        call    dma_setup
        jc      .ret
        mov     al, 0Dh
        or      al, [bp+L_MF]
        call    fdc_out
        mov     al, [bp+L_HU]
        call    fdc_out
        mov     al, [bp+L_N]
        call    fdc_out
        mov     al, [bp+L_SPT]
        call    fdc_out
        mov     al, 74h             ; gap 3
        call    fdc_out
        mov     ax, [bp+F_DX]       ; the fill byte: DL
        call    fdc_out
        call    fdc_res
        mov     ah, 90h
        jc      .ret
        call    fdc_status
        jmp     .ret
.rw:    call    fdc_rw
.ret:   mov     al, [bp+L_AX]
        mov     sp, bp
        cmp     ah, 20h             ; CF: an error (20h and up)
        jb      .clc
        or      word [bp+F_FLAGS], 1
        jmp     .pop
.clc:   and     word [bp+F_FLAGS], 0FFFEh
.pop:   pop     es
        pop     ds
        pop     bp
        pop     di
        pop     si
        pop     dx
        pop     cx
        pop     bx
        iret

spt_1m:         dw      26, 26, 15, 8, 4, 2, 1, 1
spt_640:        dw      16, 16, 8, 5, 2, 1, 1, 1
spt_144:        dw      36, 36, 18, 9, 4, 2, 1, 1

; L_HU = head << 2 | unit
set_hu: mov     al, [bp+L_H]
        shl     al, 1
        shl     al, 1
        mov     ah, [bp+L_AX]
        and     ah, 3
        or      al, ah
        mov     [bp+L_HU], al
        ret

; read (06h, 02h), write (05h), verify (01h) [bp+L_BYTES] bytes at ES:DI: one
; sector a command. AH = result.
fdc_rw:
        mov     al, [bp+L_C]
        call    fdc_seek
        or      ah, ah
        jnz     .x
.sec:   mov     cx, [bp+L_BYTES]
        or      cx, cx
        jz      .done
        cmp     cx, [bp+L_SIZE]
        jbe     .n
        mov     cx, [bp+L_SIZE]
.n:     mov     ah, [bp+L_AX+1]
        and     ah, 0Fh
        mov     al, 04h             ; DMA: write memory (read)
        mov     bl, 06h
        cmp     ah, 05h
        jne     .r
        mov     al, 08h             ; read memory (write)
        mov     bl, 05h
.r:     cmp     ah, 01h
        jne     .d
        xor     al, al              ; verify
        mov     bl, 06h
.d:     push    bx
        call    dma_setup
        pop     bx
        jc      .x
        mov     al, bl
        or      al, [bp+L_MF]
        call    fdc_out
        mov     al, [bp+L_HU]
        call    fdc_out
        mov     al, [bp+L_C]
        call    fdc_out
        mov     al, [bp+L_H]
        call    fdc_out
        mov     al, [bp+L_R]
        call    fdc_out
        mov     al, [bp+L_N]
        call    fdc_out
        mov     al, [bp+L_R]        ; EOT: this sector
        call    fdc_out
        mov     al, 1Bh
        call    fdc_out
        mov     al, 0FFh
        call    fdc_out
        call    fdc_res
        mov     ah, 90h
        jc      .x
        call    fdc_status
        or      ah, ah
        jnz     .x
        ; next
        mov     cx, [bp+L_SIZE]
        cmp     cx, [bp+L_BYTES]
        jbe     .sub
        mov     cx, [bp+L_BYTES]
.sub:   sub     [bp+L_BYTES], cx
        add     di, cx
        jnc     .nc
        mov     ax, es
        add     ax, 1000h
        mov     es, ax
.nc:    mov     ax, [bp+L_R]
        inc     ax
        mov     [bp+L_R], ax
        cmp     ax, [bp+L_SPT]
        jbe     .sec
        mov     word [bp+L_R], 1
        cmp     word [bp+L_BYTES], 0
        je      .done
        test    byte [bp+L_AX+1], 80h   ; multi-track: side 1 next
        jz      .cyl
        cmp     word [bp+L_H], 0
        jne     .cyl
        mov     word [bp+L_H], 1
        call    set_hu
        jmp     .sec
.cyl:   mov     word [bp+L_H], 0
        test    byte [bp+L_AX+1], 80h
        jnz     .h0
        mov     al, [bp+F_DX+1]         ; without MT: the same side
        and     al, 1
        mov     [bp+L_H], al
.h0:    call    set_hu
        inc     word [bp+L_C]
        mov     al, [bp+L_C]
        call    fdc_seek
        or      ah, ah
        jz      .sec
        jmp     .x
.done:  xor     ah, ah
.x:     ret

; DMA for CX bytes at ES:DI, AL = mode bits (04h write memory, 08h read memory,
; 00h verify). CF and AH = 20h if it crosses a 64KB boundary.
dma_setup:
        push    bx
        push    cx
        push    dx
        mov     bl, al
        mov     ax, es              ; the linear address: DX:AX
        mov     dx, ax
        push    cx
        mov     cl, 4
        shl     ax, cl
        mov     cl, 12
        shr     dx, cl
        pop     cx
        add     ax, di
        adc     dx, 0
        push    ax
        dec     cx
        add     ax, cx              ; the last byte in the same 64KB?
        pop     ax
        jc      .bound
        mov     bh, [bp+L_CH]
        push    ax
        mov     al, bh              ; mask
        or      al, 04h
        out     15h, al
        out     19h, al             ; clear the byte flip-flop
        mov     al, bl
        or      al, 40h             ; single transfer
        or      al, bh
        out     17h, al
        pop     ax
        push    dx
        xor     dh, dh
        mov     dl, bh              ; address port: 01h + ch * 4
        shl     dl, 1
        shl     dl, 1
        inc     dl
        out     dx, al
        mov     al, ah
        out     dx, al
        inc     dx                  ; count port: + 2
        inc     dx
        mov     al, cl
        out     dx, al
        mov     al, ch
        out     dx, al
        mov     dl, bh              ; bank: ch 2 23h, ch 3 25h
        shl     dl, 1
        add     dl, 1Fh
        pop     ax
        out     dx, al
        mov     al, bh              ; unmask
        out     15h, al
        clc
        jmp     .x
.bound: mov     ah, 20h
        stc
.x:     pop     dx
        pop     cx
        pop     bx
        ret

; wait for the FDC's request: AL = MSR; CF on time-out
fdc_rqm:
        push    cx
        push    dx
        mov     dx, 40
.o:     xor     cx, cx
.i:     in      al, 90h
        test    al, 80h
        jnz     .ok
        loop    .i
        dec     dx
        jnz     .o
        stc
        jmp     .x
.ok:    clc
.x:     pop     dx
        pop     cx
        ret

; a command / parameter byte AL
fdc_out:
        push    ax
        call    fdc_rqm
        pop     ax
        jc      .x
        out     92h, al
.x:     ret

; the result bytes into L_ST; CF on time-out
fdc_res:
        push    cx
        push    si
        xor     si, si
.l:     call    fdc_rqm
        jc      .x
        and     al, 0D0h
        cmp     al, 0D0h
        jne     .done
        in      al, 92h
        mov     [bp+si+L_ST], al
        inc     si
        cmp     si, 8
        jb      .l
.done:  clc
.x:     pop     si
        pop     cx
        ret

; seek the drive to cylinder AL: AH = 0, or E0h / 60h
fdc_seek:
        push    ax
        mov     al, 0Fh
        call    fdc_out
        mov     al, [bp+L_HU]
        call    fdc_out
        pop     ax
        call    fdc_out
        jmp     fdc_wait_seek
fdc_recal:
        mov     al, 07h
        call    fdc_out
        mov     al, [bp+L_HU]
        and     al, 3
        call    fdc_out
; SENSE INTERRUPT STATUS until the seek has ended
fdc_wait_seek:
        push    cx
        mov     cx, 2000
.l:     mov     al, 08h
        call    fdc_out
        call    fdc_res
        jc      .to
        mov     al, [bp+L_ST]
        cmp     al, 80h
        je      .n
        test    al, 20h
        jz      .n
        xor     ah, ah
        test    al, 08h             ; not ready
        jnz     .nr
        test    al, 0C0h
        jz      .x
        mov     ah, 0E0h
        jmp     .x
.nr:    mov     ah, 60h
        jmp     .x
.n:     loop    .l
.to:    mov     ah, 0E0h
.x:     pop     cx
        ret

; the result of a read / write / ID / format (L_ST): AH
fdc_status:
        xor     ah, ah
        mov     al, [bp+L_ST]       ; ST0
        test    al, 0C0h
        jz      .x
        mov     ah, 60h
        test    al, 08h
        jnz     .x
        mov     al, [bp+L_ST+1]     ; ST1
        mov     ah, 70h
        test    al, 02h
        jnz     .x
        mov     ah, 0B0h
        test    al, 20h
        jz      .nde
        test    byte [bp+L_ST+2], 20h
        jnz     .x
        mov     ah, 0A0h
        jmp     .x
.nde:   mov     ah, 50h
        test    al, 10h
        jnz     .x
        mov     ah, 0C0h
        test    al, 04h
        jnz     .x
        mov     ah, 0E0h
        test    al, 01h
        jz      .ma
        test    byte [bp+L_ST+2], 01h
        jz      .x
        mov     ah, 0F0h
        jmp     .x
.ma:    mov     ah, 30h
        test    al, 80h
        jnz     .x
        mov     ah, 0D0h            ; bad cylinder
        test    byte [bp+L_ST+2], 02h
        jnz     .x
        mov     ah, 40h             ; equipment check
        test    byte [bp+L_ST], 10h
        jnz     .x
        mov     ah, 80h
.x:     ret

; at reset: DMA mode, recalibrate both drives on both interfaces
fdd_init:
        push    bp
        mov     bp, sp
        sub     sp, 32
        mov     al, 03h             ; SPECIFY: SRT / HUT, HLT, DMA
        call    fdc_out
        mov     al, 0C1h
        call    fdc_out
        mov     al, 0Ah
        call    fdc_out
        mov     byte [bp+L_HU], 0
        call    fdc_recal
        mov     byte [bp+L_HU], 1
        call    fdc_recal
        mov     sp, bp
        pop     bp
        ret

; ================================================================== INT 1Ch
int1c:
        sti
        cld
        push    ds
        push    si
        xor     si, si
        mov     ds, si
        cmp     ah, 00h
        je      .get
        cmp     ah, 01h
        je      .set
        cmp     ah, 02h
        je      .timer
        cmp     ah, 03h
        je      .cont
        jmp     .x
.get:   call    cal_get
        jmp     .x
.set:   call    cal_set
        jmp     .x
.timer: mov     [001Ch], bx         ; the user's routine: INT 07h
        mov     [001Eh], es
        mov     [CA_TIM_CNT], cx
.cont:  push    ax
        cli
        mov     al, 36h             ; counter 0, mode 3: 10ms
        out     77h, al
        xor     al, al
        out     71h, al
        mov     al, 60h
        test    byte [BIOS_FLAG1], 80h
        jz      .t
        mov     al, 4Eh
.t:     out     71h, al
        in      al, 02h
        and     al, 0FEh
        out     02h, al
        sti
        pop     ax
.x:     pop     si
        pop     ds
        iret

; INT 08h: the interval timer
int08:  push    ax
        push    ds
        xor     ax, ax
        mov     ds, ax
        mov     al, 20h
        out     00h, al
        cmp     word [CA_TIM_CNT], 0
        je      .x
        dec     word [CA_TIM_CNT]
        jnz     .x
        in      al, 02h             ; done: mask IR0, call the user
        or      al, 01h
        out     02h, al
        pop     ds
        pop     ax
        int     07h
        iret
.x:     pop     ds
        pop     ax
        iret

; the calendar clock (uPD1990A / 4990A): 20h bits 2-0 command, 3 STB, 4 CLK,
; 5 data in; data out on 33h bit 0
cal_cmd:
        out     20h, al
        or      al, 08h
        out     20h, al
        and     al, 0F7h
        out     20h, al
        ret

; 00h: ES:BX = year, month << 4 | weekday, day, hour, minute, second (BCD).
; The uPD1990A shifts out second, minute, hour, day, weekday | month << 4 (40
; bits, lowest first); the year is kept in memory switch 8.
cal_get:
        push    ax
        push    cx
        push    dx
        push    di
        push    ds
        mov     al, 03h             ; time read
        call    cal_cmd
        mov     al, 01h             ; shift
        call    cal_cmd
        mov     di, bx
        add     di, 5
        mov     dx, 5
.byte:  xor     ah, ah
        mov     cx, 8
.bit:   in      al, 33h
        shr     al, 1
        rcr     ah, 1
        mov     al, 11h
        out     20h, al
        mov     al, 01h
        out     20h, al
        loop    .bit
        mov     [es:di], ah
        dec     di
        dec     dx
        jnz     .byte
        mov     ax, TVRAM
        mov     ds, ax
        mov     al, [MSW8]
        mov     [es:bx], al
        pop     ds
        pop     di
        pop     dx
        pop     cx
        pop     ax
        ret

; 01h: set from ES:BX (the same layout)
cal_set:
        push    ax
        push    cx
        push    dx
        push    si
        push    ds
        mov     al, 01h
        call    cal_cmd
        mov     si, bx
        add     si, 5
        mov     dx, 5
.byte:  mov     ah, [es:si]
        dec     si
        mov     cx, 8
.bit:   mov     al, ah
        and     al, 1
        ror     al, 1
        ror     al, 1
        ror     al, 1               ; bit 0 -> bit 5: data in
        or      al, 01h
        out     20h, al
        or      al, 10h
        out     20h, al
        and     al, 0EFh
        out     20h, al
        shr     ah, 1
        loop    .bit
        dec     dx
        jnz     .byte
        mov     al, 02h             ; time set
        call    cal_cmd
        mov     ax, TVRAM
        mov     ds, ax
        mov     al, [es:bx]
        mov     [MSW8], al
        pop     ds
        pop     si
        pop     dx
        pop     cx
        pop     ax
        ret

; ================================================================== the rest
; INT 19h (RS-232C): AH = 0, nothing done
int19:  xor     ah, ah
        iret

; INT 1Ah (printer): no printer; AH = 0 (output and initialize), 01h for the
; status (ready). MS-DOS hooks this vector and continues in the BIOS at the entry
; + 19h after its own STI / PUSH DS / PUSH DX, as the PC-9801 BIOS is laid out:
; the code from there pops them.
int1a:  sti
        push    ds
        push    dx
        jmp     short int1a_body
        ds      int1a + 19h - $, 90h
int1a_body:
        assert  int1a_body - int1a == 19h
        cmp     ah, 12h
        mov     ah, 0
        jne     .x
        mov     ah, 01h
.x:     pop     dx
        pop     ds
        iret

; INT 1Eh: ROM BASIC is not in this ROM (also reached from E800:0000h / 0002h)
int1e:  sti
        cld
        xor     ax, ax
        mov     ds, ax
        mov     dx, 0E120h
        call    c16
        call    c0C                 ; the text screen on
        mov     si, msg_basic
        mov     di, 0
        call    puts
.h:     hlt
        jmp     .h

; ------------------------------------------------------------------ text output
; the string at CS:SI (0-ended) to the text VRAM at byte DI, attribute E1h
puts:   push    ax
        push    di
        push    es
        mov     ax, TVRAM
        mov     es, ax
.l:     cs lodsb
        or      al, al
        jz      .x
        xor     ah, ah
        mov     [es:di], ax
        mov     byte [es:di+2000h], 0E1h
        add     di, 2
        jmp     .l
.x:     pop     es
        pop     di
        pop     ax
        ret

; ------------------------------------------------------------------ boot
boot:
        mov     dx, 0E120h
        call    c16
        mov     si, msg_title
        mov     di, 0
        call    puts
.again:
        mov     cx, 2               ; drives 0 and 1
        xor     bx, bx
.drive: push    cx
        push    bx
        ; the 1MB interface (2HD), then the 640KB one (2DD)
        mov     al, 90h
        or      al, bl
        call    try_boot
        mov     al, 70h
        or      al, bl
        call    try_boot
        pop     bx
        pop     cx
        inc     bx
        loop    .drive
        mov     si, msg_insert
        mov     di, 160 * 2
        call    puts
        ; about a second
        mov     cx, 60
.w:     push    cx
        xor     cx, cx
.w2:    loop    .w2
        pop     cx
        loop    .w
        jmp     .again

; try to boot DA/UA AL; returns if there is no disk to boot
try_boot:
        push    ax
        mov     ah, 07h             ; recalibrate
        int     1Bh
        pop     ax
        push    ax
        mov     ah, 4Ah             ; read ID (MFM), cylinder 0 head 0: CH = N
        xor     cx, cx
        xor     dx, dx
        int     1Bh
        pop     ax
        jc      .x
        mov     bx, 1FC0h           ; 1024 bytes to 1FC0:0000h
        mov     si, 1024
        cmp     ch, 2
        jne     .rd
        test    al, 20h             ; 2DD with 512-byte sectors: 1024 bytes too
        jnz     .rd
        and     al, 0Fh             ; a 1.44MB disk: 512 bytes to 1FE0:0000h
        or      al, 30h
        mov     bx, 1FE0h
        mov     si, 512
.rd:    mov     es, bx
        mov     bx, si
        xor     bp, bp
        xor     cl, cl
        mov     dx, 0001h           ; head 0, sector 1
        mov     ah, 0D6h            ; read (MT, MFM, seek)
        push    ax
        int     1Bh
        pop     ax
        jc      .x
        xor     bx, bx
        mov     ds, bx
        mov     [DISK_BOOT], al
        mov     dx, 0E100h          ; a blank text screen for what starts
        call    c16
        push    es
        push    bx
        mov     es, bx
        retf
.x:     ret

msg_title:  db  "PC-9801 compatible BIOS (emu)", 0
msg_insert: db  "Insert a system disk.", 0
msg_basic:  db  "ROM BASIC is not available.", 0

; ================================================================== LIO
; F990:0000h: the graphics library's table (in a real machine the library is in
; ROM BASIC). Software that finds no LIO driver in memory copies the entries from
; here into INT A0h-AFh itself, and would otherwise jump into empty ROM. A count,
; then for each call its interrupt number, 0 and the entry (an offset in F990h).
; The calls (GINIT, GSCREEN, GVIEW, GCOLOR1, ...) only return AH = 0 (done).
        assert  $ <= LIO_AT
        org     LIO_AT
        db      10h, 0, 0, 0
        db      0A0h, 0
        dw      lio_a0 - LIO_AT
        db      0A1h, 0
        dw      lio_a1 - LIO_AT
        db      0A2h, 0
        dw      lio_a2 - LIO_AT
        db      0A3h, 0
        dw      lio_a3 - LIO_AT
        db      0A4h, 0
        dw      lio_a4 - LIO_AT
        db      0A5h, 0
        dw      lio_a5 - LIO_AT
        db      0A6h, 0
        dw      lio_a6 - LIO_AT
        db      0A7h, 0
        dw      lio_a7 - LIO_AT
        db      0A8h, 0
        dw      lio_a8 - LIO_AT
        db      0A9h, 0
        dw      lio_a9 - LIO_AT
        db      0AAh, 0
        dw      lio_aa - LIO_AT
        db      0ABh, 0
        dw      lio_ab - LIO_AT
        db      0ACh, 0
        dw      lio_ac - LIO_AT
        db      0ADh, 0
        dw      lio_ad - LIO_AT
        db      0AEh, 0
        dw      lio_ae - LIO_AT
        db      0AFh, 0
        dw      lio_af - LIO_AT
lio_a0:  mov     ah, 0
        iret
lio_a1:  mov     ah, 0
        iret
lio_a2:  mov     ah, 0
        iret
lio_a3:  mov     ah, 0
        iret
lio_a4:  mov     ah, 0
        iret
lio_a5:  mov     ah, 0
        iret
lio_a6:  mov     ah, 0
        iret
lio_a7:  mov     ah, 0
        iret
lio_a8:  mov     ah, 0
        iret
lio_a9:  mov     ah, 0
        iret
lio_aa:  mov     ah, 0
        iret
lio_ab:  mov     ah, 0
        iret
lio_ac:  mov     ah, 0
        iret
lio_ad:  mov     ah, 0
        iret
lio_ae:  mov     ah, 0
        iret
lio_af:  mov     ah, 0
        iret

; ================================================================== key tables
; FD80:0E00h: 8 tables of 60h bytes (the shift states: normal, SHIFT, CAPS,
; SHIFT + CAPS, kana, SHIFT + kana, GRPH, CTRL), by key code: AL for the key;
; FFh = no character. For 35h (XFER), 3Eh (HOME CLR), 51h (NFER) and 52h-56h
; (f.11-f.15) the entry is AH instead (AL = 0); 36h-3Dh and 3Fh give AL = 0.
        org     KEYTBL_AT
        assert  $ < 8000h

; 0: normal
        db      1Bh, 31h, 32h, 33h, 34h, 35h, 36h, 37h, 38h, 39h, 30h, 2Dh, 5Eh, 5Ch, 08h, 09h  ; 00h-0Fh
        db      71h, 77h, 65h, 72h, 74h, 79h, 75h, 69h, 6Fh, 70h, 40h, 5Bh, 0Dh, 61h, 73h, 64h  ; 10h-1Fh
        db      66h, 67h, 68h, 6Ah, 6Bh, 6Ch, 3Bh, 3Ah, 5Dh, 7Ah, 78h, 63h, 76h, 62h, 6Eh, 6Dh  ; 20h-2Fh
        db      2Ch, 2Eh, 2Fh, 0FCh, 20h, 35h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 3Eh, 00h  ; 30h-3Fh
        db      2Dh, 2Fh, 37h, 38h, 39h, 2Ah, 34h, 35h, 36h, 2Bh, 31h, 32h, 33h, 3Dh, 30h, 2Ch  ; 40h-4Fh
        db      2Eh, 51h, 52h, 53h, 54h, 55h, 56h, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh  ; 50h-5Fh
; 1: SHIFT
        db      1Bh, 21h, 22h, 23h, 24h, 25h, 26h, 27h, 28h, 29h, 30h, 3Dh, 60h, 7Ch, 08h, 09h  ; 00h-0Fh
        db      51h, 57h, 45h, 52h, 54h, 59h, 55h, 49h, 4Fh, 50h, 7Eh, 7Bh, 0Dh, 41h, 53h, 44h  ; 10h-1Fh
        db      46h, 47h, 48h, 4Ah, 4Bh, 4Ch, 2Bh, 2Ah, 7Dh, 5Ah, 58h, 43h, 56h, 42h, 4Eh, 4Dh  ; 20h-2Fh
        db      3Ch, 3Eh, 3Fh, 5Fh, 20h, 0A5h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 5Eh, 00h  ; 30h-3Fh
        db      2Dh, 2Fh, 37h, 38h, 39h, 2Ah, 34h, 35h, 36h, 2Bh, 31h, 32h, 33h, 3Dh, 30h, 2Ch  ; 40h-4Fh
        db      2Eh, 0A1h, 0C2h, 0C3h, 0C4h, 0C5h, 0C6h, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh  ; 50h-5Fh
; 2: CAPS
        db      1Bh, 31h, 32h, 33h, 34h, 35h, 36h, 37h, 38h, 39h, 30h, 2Dh, 5Eh, 5Ch, 08h, 09h  ; 00h-0Fh
        db      51h, 57h, 45h, 52h, 54h, 59h, 55h, 49h, 4Fh, 50h, 40h, 5Bh, 0Dh, 41h, 53h, 44h  ; 10h-1Fh
        db      46h, 47h, 48h, 4Ah, 4Bh, 4Ch, 3Bh, 3Ah, 5Dh, 5Ah, 58h, 43h, 56h, 42h, 4Eh, 4Dh  ; 20h-2Fh
        db      2Ch, 2Eh, 2Fh, 0FCh, 20h, 35h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 3Eh, 00h  ; 30h-3Fh
        db      2Dh, 2Fh, 37h, 38h, 39h, 2Ah, 34h, 35h, 36h, 2Bh, 31h, 32h, 33h, 3Dh, 30h, 2Ch  ; 40h-4Fh
        db      2Eh, 51h, 52h, 53h, 54h, 55h, 56h, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh  ; 50h-5Fh
; 3: SHIFT + CAPS
        db      1Bh, 21h, 22h, 23h, 24h, 25h, 26h, 27h, 28h, 29h, 30h, 3Dh, 60h, 7Ch, 08h, 09h  ; 00h-0Fh
        db      71h, 77h, 65h, 72h, 74h, 79h, 75h, 69h, 6Fh, 70h, 7Eh, 7Bh, 0Dh, 61h, 73h, 64h  ; 10h-1Fh
        db      66h, 67h, 68h, 6Ah, 6Bh, 6Ch, 2Bh, 2Ah, 7Dh, 7Ah, 78h, 63h, 76h, 62h, 6Eh, 6Dh  ; 20h-2Fh
        db      3Ch, 3Eh, 3Fh, 5Fh, 20h, 0A5h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 5Eh, 00h  ; 30h-3Fh
        db      2Dh, 2Fh, 37h, 38h, 39h, 2Ah, 34h, 35h, 36h, 2Bh, 31h, 32h, 33h, 3Dh, 30h, 2Ch  ; 40h-4Fh
        db      2Eh, 0A1h, 0C2h, 0C3h, 0C4h, 0C5h, 0C6h, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh  ; 50h-5Fh
; 4: kana
        db      1Bh, 0C7h, 0CCh, 0B1h, 0B3h, 0B4h, 0B5h, 0D4h, 0D5h, 0D6h, 0DCh, 0CEh, 0CDh, 0B0h, 08h, 09h  ; 00h-0Fh
        db      0C0h, 0C3h, 0B2h, 0BDh, 0B6h, 0DDh, 0C5h, 0C6h, 0D7h, 0BEh, 0DEh, 0DFh, 0Dh, 0C1h, 0C4h, 0BCh  ; 10h-1Fh
        db      0CAh, 0B7h, 0B8h, 0CFh, 0C9h, 0D8h, 0DAh, 0B9h, 0D1h, 0C2h, 0BBh, 0BFh, 0CBh, 0BAh, 0D0h, 0D3h  ; 20h-2Fh
        db      0C8h, 0D9h, 0D2h, 0DBh, 20h, 35h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 3Eh, 00h  ; 30h-3Fh
        db      2Dh, 2Fh, 37h, 38h, 39h, 2Ah, 34h, 35h, 36h, 2Bh, 31h, 32h, 33h, 3Dh, 30h, 2Ch  ; 40h-4Fh
        db      2Eh, 51h, 52h, 53h, 54h, 55h, 56h, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh  ; 50h-5Fh
; 5: SHIFT + kana
        db      1Bh, 0C7h, 0CCh, 0A7h, 0A9h, 0AAh, 0ABh, 0ACh, 0ADh, 0AEh, 0A6h, 0CEh, 0CDh, 0B0h, 08h, 09h  ; 00h-0Fh
        db      0C0h, 0C3h, 0A8h, 0BDh, 0B6h, 0DDh, 0C5h, 0C6h, 0D7h, 0BEh, 0DEh, 0A2h, 0Dh, 0C1h, 0C4h, 0BCh  ; 10h-1Fh
        db      0CAh, 0B7h, 0B8h, 0CFh, 0C9h, 0D8h, 0DAh, 0B9h, 0A3h, 0AFh, 0BBh, 0BFh, 0CBh, 0BAh, 0D0h, 0D3h  ; 20h-2Fh
        db      0A4h, 0A1h, 0A5h, 0DBh, 20h, 0A5h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 5Eh, 00h  ; 30h-3Fh
        db      2Dh, 2Fh, 37h, 38h, 39h, 2Ah, 34h, 35h, 36h, 2Bh, 31h, 32h, 33h, 3Dh, 30h, 2Ch  ; 40h-4Fh
        db      2Eh, 0A1h, 0C2h, 0C3h, 0C4h, 0C5h, 0C6h, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh  ; 50h-5Fh
; 6: GRPH
        db      1Bh, 0FFh, 0FFh, 0FFh, 0FFh, 0F2h, 0F3h, 0F4h, 0F5h, 0F6h, 0F7h, 8Ch, 8Bh, 0F1h, 08h, 09h  ; 00h-0Fh
        db      9Ch, 9Dh, 0E4h, 0E5h, 0EEh, 0EFh, 0F0h, 0E8h, 0E9h, 8Dh, 8Ah, 0FFh, 0Dh, 9Eh, 9Fh, 0E6h  ; 10h-1Fh
        db      0E7h, 0ECh, 0EDh, 0EAh, 0EBh, 8Eh, 89h, 94h, 0FFh, 80h, 81h, 82h, 83h, 84h, 85h, 86h  ; 20h-2Fh
        db      87h, 88h, 97h, 0FFh, 20h, 35h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 0FFh, 00h  ; 30h-3Fh
        db      2Dh, 2Fh, 98h, 91h, 99h, 95h, 0E1h, 0E2h, 0E3h, 0E0h, 93h, 8Fh, 92h, 96h, 9Ah, 90h  ; 40h-4Fh
        db      9Bh, 51h, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh  ; 50h-5Fh
; 7: CTRL
        db      1Bh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 1Eh, 1Ch, 08h, 09h  ; 00h-0Fh
        db      11h, 17h, 05h, 12h, 14h, 19h, 15h, 09h, 0Fh, 10h, 00h, 1Bh, 0Dh, 01h, 13h, 04h  ; 10h-1Fh
        db      06h, 07h, 08h, 0Ah, 0Bh, 0Ch, 0FFh, 0FFh, 1Dh, 1Ah, 18h, 03h, 16h, 02h, 0Eh, 0Dh  ; 20h-2Fh
        db      0FFh, 0FFh, 0FFh, 1Fh, 20h, 0B5h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 00h, 0FFh, 00h  ; 30h-3Fh
        db      2Dh, 2Fh, 37h, 38h, 39h, 2Ah, 34h, 35h, 36h, 2Bh, 31h, 32h, 33h, 3Dh, 30h, 2Ch  ; 40h-4Fh
        db      2Eh, 0B1h, 0D2h, 0D3h, 0D4h, 0D5h, 0D6h, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh, 0FFh  ; 50h-5Fh
key_end:
        assert  key_end - KEYTBL_AT == 8 * 60h, "the key tables are 8 x 60h bytes"

; ================================================================== no ROM BASIC
; F800:7FE0h: basic.asm, at E8000h where N88-BASIC(86) would be, jumps here. A disk
; in the N88-BASIC(86) format boots through its IPL, which loads the disk BASIC
; and then enters ROM BASIC at E800:0002h; without this it ran on into empty ROM.
        org     7FE0h
no_basic:
        jmp     int1e

; ================================================================== reset vector
        org     7FF0h
        jmp     far BIOSSEG:start
        db      "PC98EMU"
        org     7FFFh
        db      0FFh
