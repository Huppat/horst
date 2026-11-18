/* Eintritt-Programm des Horst-Installers: der erste Byteblock der Installer-Datei.

   Warum es das gibt: die Installer-Datei fing bisher mit einem Shell-Skript an. Der Desktop
   schaut in die ersten Bytes und sagt "application/x-shellscript" - und bietet einen
   Texteditor oder ein Terminal-Fenster an, statt das Programm laufen zu lassen. Auf einem
   Ubuntu-Desktop nachgewiesen:
       file --mime-type  ->  text/x-shellscript
       gio info          ->  standard::content-type: application/x-shellscript
   Ein Doppelklick konnte so nie das Installer-Fenster ergeben.

   Dieses Programm aendert das: Die Datei faengt mit einem ELF-Programm an, der Desktop sieht
   "application/x-executable" und fuehrt sie aus. Es braucht nichts außer der C-Bibliothek -
   keine Qt-Bibliothek, kein C++, kein Python, kein Paket. Es kann also auch dann anfangen,
   wenn auf dem Rechner noch gar nichts installiert ist (genau dafuer ist die Vorab-Stufe da).

   Was es tut, in dieser Reihenfolge:
     1. eigene Datei oeffnen (ueber /proc/self/exe, damit auch ein umbenannter Pfad klappt)
     2. Fusszeile am Dateiende lesen: "HORSTPKG", Paketgroesse, Fassung - und pruefen, ob die
        Datei ueberhaupt ein vollständiger Horst-Installer ist
     3. die Vorab-Stufe (fester Block nach diesem Programm) in den Cache schreiben, ausführbar
     4. HORST_ANFANG und HORST_QUELLDATEI ins Umfeld setzen: die Vorab-Stufe weiss dann, dass
        Qt-Stub und Paket in der Originaldatei liegen und wo genau
     5. /bin/bash auf dieser Vorab-Stufe aufrufen und Platz machen (execv, kein Unterprozess)

   Datei-Aufbau des Installers:
     [Eintritt-Programm, aufgefuellt auf EINTRITT] [Vorab-Skript, aufgefuellt auf VORAB_LAENGE]
     [Qt-Stub] [Paket] [64 Byte Fusszeile]

   Gebaut wird dieses Programm von ./build-installer.sh mit cc - es ist die einzige Datei im
   Installer, die ganz ohne Qt auskommen muss. Das Installer-Fenster selbst liegt in
   installer/horst-installer.cpp (unveraendert). */

#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

/* Muss zu build-installer.sh passen: die Vorab-Stufe beginnt genau bei EINTRITT. */
#define EINTRITT      (1024 * 1024)
#define VORAB_LAENGE  65536
#define FUSSZEILE     64

static void fehler(const char *text)
{
    fprintf(stderr, "FEHLER beim Start des Horst-Installers: %s\n", text);
    fflush(stderr);
}

/* Cache-Ort bestimmen - nichts nach /tmp: /tmp liegt im Speicher, und ein Installer dieser
   Groesse gehoert auf die Festplatte. */
static void cache_bestimmen(char *cache, size_t groesse)
{
    const char *xdg = getenv("XDG_CACHE_HOME");
    const char *home = getenv("HOME");
    char teil[4200];

    if (xdg && *xdg)
        snprintf(cache, groesse, "%s", xdg);
    else if (home && *home)
        snprintf(cache, groesse, "%s/.cache", home);
    else
        snprintf(cache, groesse, "/var/tmp");

    /* Ordner anlegen, Pfadstueck fuer Pfadstueck (wie mkdir -p) */
    snprintf(teil, sizeof(teil), "%s", cache);
    for (char *s = teil + 1; *s; ++s) {
        if (*s == '/') {
            *s = '\0';
            if (mkdir(teil, 0755) != 0 && errno != EEXIST)
                break;
            *s = '/';
        }
    }
    if (mkdir(teil, 0755) != 0 && errno != EEXIST)
        snprintf(cache, groesse, "/var/tmp");
}

int main(int argc, char **argv)
{
    char selbst[4096];
    char cache[4096];
    char skript_pfad[4300];
    char anfang_text[32];
    unsigned char fuss[FUSSZEILE];
    unsigned char puffer[16384];
    unsigned long long paketgroesse = 0;
    ssize_t laenge;
    long gesamt;
    FILE *datei;
    FILE *ziel;
    int i;

    /* 1. eigene Datei finden */
    laenge = readlink("/proc/self/exe", selbst, sizeof(selbst) - 1);
    if (laenge <= 0) {
        fehler("der Pfad zu dieser Datei konnte nicht gelesen werden.");
        return 1;
    }
    selbst[laenge] = '\0';

    datei = fopen(selbst, "rb");
    if (!datei) {
        fprintf(stderr, "FEHLER: %s konnte nicht geoeffnet werden: %s\n",
                selbst, strerror(errno));
        fflush(stderr);
        return 1;
    }

    /* 2. Datei vermessen, Fusszeile lesen */
    if (fseek(datei, 0, SEEK_END) != 0) {
        fehler("die Datei konnte nicht vermessen werden.");
        fclose(datei);
        return 1;
    }
    gesamt = ftell(datei);
    if (gesamt < EINTRITT + VORAB_LAENGE + FUSSZEILE) {
        fehler("diese Datei ist zu klein fuer einen Horst-Installer.");
        fclose(datei);
        return 1;
    }

    memset(fuss, 0, sizeof(fuss));
    fseek(datei, gesamt - FUSSZEILE, SEEK_SET);
    if (fread(fuss, 1, FUSSZEILE, datei) != (size_t)FUSSZEILE
        || memcmp(fuss, "HORSTPKG", 8) != 0) {
        fehler("in dieser Datei ist kein Horst-Paket (die Fusszeile fehlt).");
        fclose(datei);
        return 1;
    }

    for (i = 7; i >= 0; --i)
        paketgroesse = (paketgroesse << 8) | fuss[8 + i];

    {
        char fassung[49];
        memcpy(fassung, fuss + 16, 48);
        fassung[48] = '\0';

        if (paketgroesse == 0
            || paketgroesse > (unsigned long long)(gesamt - FUSSZEILE - EINTRITT - VORAB_LAENGE)) {
            fehler("die Groessen in der Fusszeile passen nicht zur Datei.");
            fclose(datei);
            return 1;
        }

        /* 3. Vorab-Stufe in den Cache schreiben */
        cache_bestimmen(cache, sizeof(cache));
        snprintf(skript_pfad, sizeof(skript_pfad), "%s/horst-vorab-%s.sh", cache,
                 fassung[0] ? fassung : "aktuell");

        ziel = fopen(skript_pfad, "wb");
        if (!ziel) {
            fprintf(stderr, "FEHLER: %s konnte nicht geschrieben werden: %s\n",
                    skript_pfad, strerror(errno));
            fflush(stderr);
            fclose(datei);
            return 1;
        }
        fseek(datei, EINTRITT, SEEK_SET);
        {
            size_t noch = (size_t)VORAB_LAENGE;
            while (noch > 0) {
                size_t n = noch < sizeof(puffer) ? noch : sizeof(puffer);
                size_t gelesen = fread(puffer, 1, n, datei);
                if (gelesen == 0)
                    break;
                if (fwrite(puffer, 1, gelesen, ziel) != gelesen) {
                    fehler("die Vorab-Stufe konnte nicht geschrieben werden.");
                    fclose(ziel);
                    fclose(datei);
                    return 1;
                }
                noch -= gelesen;
            }
        }
        fclose(ziel);
    }
    fclose(datei);

    if (chmod(skript_pfad, 0755) != 0) {
        fprintf(stderr, "FEHLER: %s ist nicht ausfuehrbar zu machen: %s\n",
                skript_pfad, strerror(errno));
        fflush(stderr);
        return 1;
    }

    /* 4. Der Vorab-Stufe sagen, wo die Blöcke wirklich stehen. Ohne diese Hinweise suchte
       sie an Byte 65536 - dort steht aber das Eintritt-Programm, und ihr eigenes $0
       enthaelt Qt-Stub und Paket gar nicht. */
    snprintf(anfang_text, sizeof(anfang_text), "%ld", (long)(EINTRITT + VORAB_LAENGE));
    setenv("HORST_ANFANG", anfang_text, 1);
    setenv("HORST_QUELLDATEI", selbst, 1);

    /* 5. Vorab-Stufe starten (execv: dieses Programm verschwindet, bash uebernimmt) */
    {
        char *argumente[64];
        int anzahl = 0;
        argumente[anzahl++] = (char *)"bash";
        argumente[anzahl++] = skript_pfad;
        for (i = 1; i < argc && anzahl < 62; ++i)
            argumente[anzahl++] = argv[i];
        argumente[anzahl] = NULL;

        execv("/bin/bash", argumente);
    }

    fprintf(stderr, "FEHLER: /bin/bash konnte nicht gestartet werden: %s\n", strerror(errno));
    fflush(stderr);
    return 127;
}
