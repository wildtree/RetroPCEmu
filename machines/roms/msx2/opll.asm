; The mark of an MSX-MUSIC (FM-PAC) ROM without its BASIC extension: software
; looks for "APRLOPLL" at 4018h in some slot and then drives the YM2413 at
; ports 7Ch-7Dh itself. No "AB" header, so the BIOS does not call into it.
; Replaced by FMBIOS.ROM when that file is present.

        org 4000h
        ds 18h, 0FFh
        db "APRLOPLL"
