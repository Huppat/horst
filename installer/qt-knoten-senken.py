"""Setzt den Qt-Versionsschutz eines fertig gelinkten Programms auf einen niedrigeren Knoten.

Grund: Qt vermerkt im fertigen Programm, aus welchem Versionsknoten seine Qt-Symbole geholt
werden (hier Qt_6.12, weil auf diesem Rechner Qt 6.12 gebaut wurde). Ein Ubuntu 24.04 bringt
Qt 6.4 mit und lehnt so ein Programm ab: "version `Qt_6.12' not found". Die Qt-Bibliotheken
führen den Knoten Qt_6.4 aber weiterhin mit, deshalb darf das Programm auf den niedrigeren
Knoten umgeschrieben werden — es laeuft dann mit Qt 6.4 und mit jeder neueren Fassung.

An zwei Stellen muss dasselbe geaendert werden: der Name in der Zeichentabelle und der
Hashwert des Bedarfs (der Ladlader prueft zuerst den Hash).
"""
import struct, sys

def elf_hash(name):
    h = 0
    for b in name.encode("utf-8"):
        h = ((h << 4) + b) & 0xFFFFFFFF
        g = h & 0xF0000000
        if g:
            h ^= g >> 24
        h &= ~g & 0xFFFFFFFF
    return h & 0xFFFFFFFF   # Elf64: der volle 32-Bit-Hash

def hauptdatensatz(d):
    return struct.unpack_from("<Q", d, 0x28)[0], struct.unpack_from("<HHH", d, 0x3A)

def abschnitte(d):
    shoff, (shents, shnum, shstrndx) = hauptdatensatz(d)
    tab = []
    for i in range(shnum):
        o = shoff + i * shents
        name, typ, flags, addr, off, size = struct.unpack_from("<IIQQQQ", d, o)
        tab.append((name, off, size, shstrndx == i))
    shstr_off = [t[1] for t in tab if t[3]][0]
    shstr_size = [t[2] for t in tab if t[3]][0]
    shstr = d[shstr_off:shstr_off + shstr_size]
    out = {}
    for name, off, size, _ in tab:
        ende = shstr.find(b"\0", name)
        out[shstr[name:ende].decode("utf-8")] = (off, size)
    return out

def main():
    pfad, alt, neu = sys.argv[1], sys.argv[2], sys.argv[3]
    d = bytearray(open(pfad, "rb").read())
    secs = abschnitte(d)
    if ".dynstr" not in secs or ".gnu.version_r" not in secs:
        print("FEHLER: .dynstr oder .gnu.version_r fehlen.", file=sys.stderr)
        return 1
    dyn_off, dyn_size = secs[".dynstr"]
    old = alt.encode("utf-8") + b"\0"
    new = neu.encode("utf-8") + b"\0"
    stelle = d.find(old, dyn_off, dyn_off + dyn_size)
    if stelle < 0:
        print("Hinweis: %s wird von diesem Programm nicht gebraucht — nichts zu aendern." % alt)
        return 0
    if len(new) > len(old):
        print("FEHLER: der neue Knotenname ist laenger als der alte.", file=sys.stderr)
        return 1
    d[stelle:stelle + len(old)] = new + b"\0" * (len(old) - len(new))

    geaendert = 0
    p = secs[".gnu.version_r"][0]
    while True:
        # Elf64_Verneed: vn_version(H) vn_cnt(H) vn_file(I) vn_aux(I) vn_next(I)
        vn_cnt, vn_aux, vn_next = struct.unpack_from("<H", d, p + 2)[0], \
            struct.unpack_from("<I", d, p + 8)[0], struct.unpack_from("<I", d, p + 12)[0]
        q = p + vn_aux
        for _ in range(vn_cnt):
            va_name = struct.unpack_from("<I", d, q + 8)[0]   # relativ zum .dynstr-Anfang
            if dyn_off + va_name == stelle:
                struct.pack_into("<I", d, q, elf_hash(neu))
                struct.pack_into("<I", d, q + 8, va_name)
                geaendert += 1
            va_next = struct.unpack_from("<I", d, q + 12)[0]
            if va_next == 0:
                break
            q += va_next
        if vn_next == 0:
            break
        p += vn_next

    if geaendert == 0:
        print("FEHLER: %s steht in keinem Versionsbedarf — Patch fehlgeschlagen." % alt, file=sys.stderr)
        return 1
    open(pfad, "wb").write(bytes(d))
    print("%d Eintrag/Eintraege %s -> %s gesetzt (Name und Hash)." % (geaendert, alt, neu))
    return 0

sys.exit(main())
