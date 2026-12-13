; E8000h of PC-9801VM2-COMPAT (machines/pc9801vm2_compat.toml), where N88-BASIC(86)
; begins in a real machine. This ROM has no BASIC: its entries at E800:0000h and
; E800:0002h go to the BIOS (bios.asm, F800:7FE0h), which shows "ROM BASIC is not
; available." and stops. The IPL of a disk in the N88-BASIC(86) format (track 0 of
; 128-byte sectors, the disk BASIC on the next tracks, the files from track 35)
; loads the disk BASIC into RAM and then jumps to E800:0002h. The rest of
; E8000h-F7FFFh is empty (FFh).

        cpu     v30

NO_BASIC        equ 7FE0h       ; in segment F800h

        org     0
        jmp     short enter     ; E800:0000h
        jmp     short enter     ; E800:0002h
enter:  jmp     far 0F800h:NO_BASIC
