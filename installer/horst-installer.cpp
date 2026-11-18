// Doppelklick-Installer für Ubuntu/Debian.
//
// Das fertige Programm trägt das komplette Paket am Dateiende, gefolgt von einem
// 64-Byte-Footer (siehe Footer-Struct). Dadurch gibt es für den Nutzer nur EINE Datei:
// doppelklicken, "Installieren" drücken, fertig. Gebaut wird sie von ./build-installer.sh.
// Dieses Programm allein enthält noch kein Paket.
//
// Das angehängte Paket ist ein Debian-.deb und beginnt mit "!<arch>". Andere Paketformen
// werden abgelehnt, nicht geraten — für Arch/CachyOS gibt es ./build-installer-arch.sh mit
// der eingefrorenen Quelle horst-installer-arch.cpp.
//
// Root-Rechte: eine Passwortabfrage für den ganzen Installer (sudo -v), danach läuft alles
// über den Zeitstempel (sudo -n).

#include <QApplication>
#include <QButtonGroup>
#include <QByteArray>
#include <QCheckBox>
#include <QCloseEvent>
#include <QDateTime>
#include <QDir>
#include <QElapsedTimer>
#include <QEventLoop>
#include <QFile>
#include <QFileDialog>
#include <QFileInfo>
#include <QFrame>
#include <QGroupBox>
#include <QHash>
#include <QHBoxLayout>
#include <QInputDialog>
#include <QLabel>
#include <QLineEdit>
#include <QNetworkAccessManager>
#include <QNetworkReply>
#include <QNetworkRequest>
#include <QPair>
#include <QPixmap>
#include <QPalette>
#include <QProcess>
#include <QProgressBar>
#include <QStandardPaths>
#include <QPushButton>
#include <QRadioButton>
#include <QRegularExpression>
#include <QSet>
#include <QStackedWidget>
#include <QStringList>
#include <QTextEdit>
#include <QTextStream>
#include <QTimer>
#include <QVector>
#include <QVBoxLayout>
#include <QWidget>

#include <cstdint>
#include <functional>

#include <pwd.h>
#include <sys/stat.h>
#include <unistd.h>
#include <cstring>

namespace {

constexpr char kMagic[8] = {'H', 'O', 'R', 'S', 'T', 'P', 'K', 'G'};
constexpr qint64 kFooterSize = 64;

#pragma pack(push, 1)
struct Footer {
    char magic[8];
    quint64 payload_size;
    char version[48];
};
#pragma pack(pop)
static_assert(sizeof(Footer) == kFooterSize, "Footer muss exakt 64 Byte groß sein");

struct Payload {
    bool valid = false;
    QString error;
    QString version;
    qint64 offset = 0;
    quint64 size = 0;
};

// Liest den Footer am Ende der eigenen Programmdatei und bestimmt daraus, wo das
// angehängte Paket liegt.
Payload readPayloadInfo(const QString &exePath)
{
    Payload result;
    QFile self(exePath);
    if (!self.open(QIODevice::ReadOnly)) {
        result.error = QStringLiteral("Die Installationsdatei konnte nicht gelesen werden.");
        return result;
    }

    const qint64 total = self.size();
    if (total < kFooterSize) {
        result.error = QStringLiteral("Die Installationsdatei ist unvollständig.");
        return result;
    }

    self.seek(total - kFooterSize);
    Footer footer{};
    if (self.read(reinterpret_cast<char *>(&footer), kFooterSize) != kFooterSize) {
        result.error = QStringLiteral("Die Installationsdatei ist unvollständig.");
        return result;
    }

    if (std::memcmp(footer.magic, kMagic, sizeof(kMagic)) != 0) {
        result.error = QStringLiteral(
            "In dieser Datei steckt kein Horst-Paket. Vermutlich wurde sie beim "
            "Herunterladen beschädigt — bitte lade sie noch einmal neu.");
        return result;
    }

    const qint64 payloadSize = static_cast<qint64>(footer.payload_size);
    if (payloadSize <= 0 || payloadSize > total - kFooterSize) {
        result.error = QStringLiteral("Die Installationsdatei ist beschädigt.");
        return result;
    }

    // version[] ist null-terminiert aufgefüllt; strnlen schützt vor fehlendem Abschluss.
    result.version = QString::fromUtf8(footer.version, strnlen(footer.version, sizeof(footer.version)));
    result.offset = total - kFooterSize - payloadSize;
    result.size = footer.payload_size;

    // Das angehängte Paket muss ein Debian-.deb sein: ein .deb ist ein ar-Archiv und beginnt
    // mit "!<arch>". Der Name der Datei sagt darüber nichts, also wird hier nicht geraten —
    // was nicht mit "!<arch>" beginnt, wird abgelehnt statt als fremde Paketform behandelt.
    self.seek(result.offset);
    char kennung[8] = {};
    if (self.read(kennung, 8) != 8 || std::memcmp(kennung, "!<arch>", 7) != 0) {
        result.error = QStringLiteral(
            "Das angehängte Paket ist kein Ubuntu-Paket. Für Arch/CachyOS gibt es einen "
            "eigenen Installer — bitte die Datei von ./build-installer-arch.sh benutzen.");
        return result;
    }

    result.valid = true;
    return result;
}

// ── Nachschau: was ist auf diesem Rechner schon zu finden? ──────────────────────
// Das Fenster braucht das, bevor der erste Klick fällt: die Grafikkarte benennen,
// vorhandene Dienste aufzählen und vor allem den Server finden, der schon auf einem
// der bekannten Ports antwortet — der wird nämlich benutzt statt eine zweite Engine
// daneben zu installieren.

struct Nachschau {
    QString kartenName, kartenArch, kartenTreiber;
    int kartenRamMiB = 0;
    bool karteUnbekannt = false;      // ohne compute_cap
    bool hatKarte = false;
    bool llamaDa = false, strataDa = false, ollamaDa = false, lmstudioDa = false;
    QString laufendeAdresse;          // leer, wenn keiner antwortet
    QString laufenderDienst;          // "strata" | "llama" | "ollama" | "lmstudio" | ""
    QString fundText;                 // Zeile für das Fenster
};

// Ein Programm kurz laufen lassen und seine Standardausgabe holen. Leere Antwort bei
// allem, was nicht gefunden wird, nicht läuft oder zu lange braucht.
QString laufAusgeben(const QString &programm, const QStringList &argumente, int zeitlimitMs = 5000)
{
    QProcess prozess;
    prozess.start(programm, argumente);
    if (!prozess.waitForStarted(zeitlimitMs))
        return QString();
    if (!prozess.waitForFinished(zeitlimitMs)) {
        prozess.kill();
        prozess.waitForFinished(1000);
        return QString();
    }
    if (prozess.exitStatus() != QProcess::NormalExit)
        return QString();
    return QString::fromUtf8(prozess.readAllStandardOutput()).trimmed();
}

// Farbe für die erklärenden Texte in diesem Fenster. "palette(mid)" war der Fehler dahinter:
// auf einem dunklen Thema ist mid kaum heller als der Hintergrund, und genau deshalb waren die
// Erläuterungen unter den Auswahlkästen praktisch nicht zu lesen (gemeldet von einem Nutzer,
// der erst nachträglich sah, dass dort überhaupt Text steht). Gemischt wird stattdessen der
// eigentliche Textton mit dem Hintergrund — 70 zu 30. Auf dunklem Grund entsteht so ein heller
// Ton (Kontrastverhältnis gut 7 zu 1), auf hellem Grund ein dunkler; in beiden Fällen bleibt
// der Text deutlich secondary zur Überschrift und ist trotzdem lesbar.
QString hinweisTextFarbe(const QWidget *widget)
{
    const QPalette palette = widget->palette();
    const QColor grund = palette.color(QPalette::Window);
    const QColor text  = palette.color(QPalette::WindowText);
    const int mischung = (text.red() * 70 + grund.red() * 30) / 100;
    const int mismatch = (text.green() * 70 + grund.green() * 30) / 100;
    const int miscblau = (text.blue() * 70 + grund.blue() * 30) / 100;
    return QStringLiteral("color: rgb(%1, %2, %3);").arg(mischung).arg(mismatch).arg(miscblau);
}

// Ein Paket, das dpkg auf diesem Rechner kennt. dpkg-query antwortet leer, wenn das Paket
// nicht installiert ist — dann zählt die Antwort nicht.
bool paketDa(const QString &name)
{
    return !laufAusgeben(QStringLiteral("dpkg-query"),
                         {QStringLiteral("-W"), QStringLiteral("-f=${Version}"), name}).isEmpty();
}

// Dasselbe für mehrere mögliche Paketnamen. Ubuntu kennt llama.cpp erst ab 25.10 und dort in
// Stücken ("llama.cpp", "llama.cpp-tools"), auf 24.04 gibt es keines davon. Einer reicht.
bool paketDaEinesVon(const QStringList &namen)
{
    for (const QString &name : namen)
        if (paketDa(name))
            return true;
    return false;
}

// Was an Horst auf diesem Rechner schon gesetzt ist. Nur dpkg weiß das sicher: ein
// installiertes Paket ist der einzige Grund, warum /opt/Horst überhaupt existiert, und es
// kennt dabei auch die Fassung.
struct HorstPaket {
    bool installiert = false;
    QString fassung;              // "0.1.258" aus dpkg — leer ohne Paket
    bool gleicheFassung = false;  // die Installationsdatei bringt dieselbe Zahl
};

HorstPaket horstNachschau(const QString &bringteFassung)
{
    HorstPaket p;
    // dpkg-query nennt die Zahl allein. Ohne Paket antwortet es leer — dann ist nichts
    // installiert.
    p.fassung = laufAusgeben(QStringLiteral("dpkg-query"),
                             {QStringLiteral("-W"), QStringLiteral("-f=${Version}"),
                              QStringLiteral("horsti")}).trimmed();
    if (p.fassung.isEmpty())
        return p;
    p.installiert = true;
    // dpkg hängt der Fassung manchmal eine Bauzahl an ("…-1"), die Installationsdatei nennt
    // nur die Zahl — verglichen wird der vordere Teil, sonst wäre "gleich" nie zu erreichen.
    p.gleicheFassung = !bringteFassung.isEmpty()
                       && p.fassung.section(QLatin1Char('-'), 0, 0) == bringteFassung;
    return p;
}

// Die Grafikkarte. Leert die Spalte compute_cap, ist das Rechenwerk unbekannt: dann
// sucht Strata selbst, und llama.cpp fragt den Nutzer.
void kartenNachschau(Nachschau *n)
{
    QString ausgabe = laufAusgeben(
        QStringLiteral("nvidia-smi"),
        {QStringLiteral("--query-gpu=name,compute_cap,driver_version,memory.total"),
         QStringLiteral("--format=csv,noheader,nounits")});

    // Ein Treiber, der nicht geladen ist, schreibt einen Fehlersatz statt einer Karte.
    if (ausgabe.contains(QStringLiteral("NVIDIA-SMI"), Qt::CaseInsensitive)
        || ausgabe.contains(QStringLiteral("couldn't communicate"), Qt::CaseInsensitive)
        || ausgabe.contains(QStringLiteral("no devices"), Qt::CaseInsensitive)
        || ausgabe.contains(QStringLiteral("failed"), Qt::CaseInsensitive)) {
        ausgabe.clear();
    }

    if (!ausgabe.isEmpty()) {
        const QStringList spalten = ausgabe.section(QLatin1Char('\n'), 0, 0).split(QLatin1Char(','));
        if (spalten.size() >= 4) {
            n->hatKarte = true;
            n->kartenName = spalten.at(0).trimmed();
            n->kartenArch = spalten.at(1).trimmed();
            n->kartenTreiber = spalten.at(2).trimmed();
            n->kartenRamMiB = spalten.at(3).trimmed().toInt();
            n->karteUnbekannt = n->kartenArch.isEmpty();
            return;
        }
    }

    // Kein nvidia-smi (oder keine NVIDIA-Karte): die PCI-Klasse entscheidet, nicht ein
    // Wort irgendwo in der Zeile — eine als „3D NAND" verkaufte SSD ist keine Grafikkarte.
    static const QRegularExpression klasse(
        QStringLiteral("^[^ ]+ (VGA compatible controller|3D controller|Display controller)[^:]*: *(.+)$"),
        QRegularExpression::CaseInsensitiveOption);
    const QStringList zeilen = laufAusgeben(QStringLiteral("lspci"), {}).split(QLatin1Char('\n'));
    for (const QString &zeile : zeilen) {
        const QRegularExpressionMatch treffer = klasse.match(zeile);
        if (!treffer.hasMatch())
            continue;
        n->hatKarte = true;
        n->kartenName = treffer.captured(2).trimmed();
        n->karteUnbekannt = true;   // ohne nvidia-smi ist das Rechenwerk nicht zu erfahren
        return;
    }
}

// Die bekannten Formen von Engine und Server auf diesem Rechner.
void dienstNachschau(Nachschau *n)
{
    const QString heim = QDir::homePath();
    const auto da = [&heim](const QString &pfad) { return QFileInfo::exists(heim + pfad); };

    n->llamaDa = QFileInfo::exists(QStringLiteral("/usr/bin/llama-server"))
                 || da(QStringLiteral("/bin/ki-server.sh"))
                 || da(QStringLiteral("/.local/share/horsti/llama/bin/llama-server"))
                 || paketDaEinesVon({QStringLiteral("llama.cpp"), QStringLiteral("llama.cpp-tools")});
    n->strataDa = da(QStringLiteral("/.local/share/strata/terminal/current"))
                  || da(QStringLiteral("/.local/bin/strata"));
    n->ollamaDa = QFileInfo::exists(QStringLiteral("/usr/bin/ollama"))
                  || QFileInfo::exists(QStringLiteral("/usr/share/ollama"))
                  || paketDa(QStringLiteral("ollama"));
    n->lmstudioDa = da(QStringLiteral("/.lmstudio/models"));
}

// Antwortet dieser Port? Kein curl — curl steht in keiner Paketabhängigkeit, und auf
// einem frischen System ist es nicht gesetzt.
bool portAntwortet(QNetworkAccessManager &verwalter, const QString &adresse)
{
    QNetworkRequest anfrage{QUrl(adresse)};
    anfrage.setTransferTimeout(2000);
    QNetworkReply *antwort = verwalter.get(anfrage);

    QEventLoop schleife;
    QTimer zeitlimit;
    zeitlimit.setSingleShot(true);
    QObject::connect(antwort, &QNetworkReply::finished, &schleife, &QEventLoop::quit);
    QObject::connect(&zeitlimit, &QTimer::timeout, [&antwort, &schleife] {
        antwort->abort();
        schleife.quit();
    });
    zeitlimit.start(2000);
    schleife.exec();
    zeitlimit.stop();

    const int code = antwort->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
    antwort->deleteLater();
    return code == 200;
}

// Vorwärtsangaben: die Lauscher-Helfer (unten, bei der Suche) werden schon in der
// Nachschau gebraucht — ein Port wird einem Programm nur zugeschrieben, wenn der
// lauschende Prozess selbst als dieses Programm erkannt wird.
QString portVon(const QString &basis);
QString lauscherBefehl(const QString &port);
QString engineDesLauschers(const QString &befehl);
QString portBesitzer(QNetworkAccessManager &verwalter, const QString &basis);

// Der erste Port, der antwortet, ist der benutzte. Benannt wird der Dienst dahinter nach
// dem lauschenden Prozess selbst — nicht nach der Portliste, denn llama.cpp und Strata
// benutzen dieselbe Portnummer. Antwortet etwas aus einer unbekannten Form, bleibt der
// Name leer und die Adresse wird trotzdem benutzt.
void serverNachschau(Nachschau *n)
{
    static const char *basen[] = {
        "http://127.0.0.1:8080", "http://127.0.0.1:11434",
        "http://127.0.0.1:1234", "http://127.0.0.1:9931",
    };
    QNetworkAccessManager verwalter;
    for (const char *basis : basen) {
        const QString grund = QString::fromLatin1(basis);
        const QString besitzer = portBesitzer(verwalter, grund);
        if (besitzer.isEmpty())
            continue;
        n->laufendeAdresse = grund;
        if (besitzer != QLatin1String("nicht zuzuordnen"))
            n->laufenderDienst = besitzer;
        return;
    }
}

Nachschau nachsehen()
{
    Nachschau n;
    kartenNachschau(&n);
    dienstNachschau(&n);
    serverNachschau(&n);

    QStringList teile;
    if (n.hatKarte) {
        QString karte = n.kartenName;
        if (n.kartenRamMiB > 0)
            karte += QStringLiteral(" (%1 GB)").arg(QString::number(n.kartenRamMiB / 1024.0, 'f', 1));
        if (!n.kartenArch.isEmpty())
            karte += QStringLiteral(", Rechenwerk %1").arg(n.kartenArch);
        teile << karte;
    } else {
        teile << QStringLiteral("keine Grafikkarte gefunden");
    }
    if (n.karteUnbekannt)
        teile << QStringLiteral("Rechenwerk unbekannt");

    QStringList vorrat;
    if (n.llamaDa)
        vorrat << QStringLiteral("llama.cpp");
    if (n.strataDa)
        vorrat << QStringLiteral("Strata");
    if (n.ollamaDa)
        vorrat << QStringLiteral("Ollama");
    if (n.lmstudioDa)
        vorrat << QStringLiteral("LM Studio");
    teile << (vorrat.isEmpty() ? QStringLiteral("kein KI-Dienst gefunden")
                               : QStringLiteral("schon da: ") + vorrat.join(QStringLiteral(", ")));

    if (!n.laufendeAdresse.isEmpty()) {
        teile << (n.laufenderDienst.isEmpty()
                      ? QStringLiteral("auf %1 antwortet ein Server, nicht zuzuordnen").arg(n.laufendeAdresse)
                      : QStringLiteral("%1 läuft schon auf %2").arg(n.laufenderDienst, n.laufendeAdresse));
    }

    n.fundText = teile.join(QStringLiteral(" · "));
    return n;
}

// ── Suche nach Engine und Modellordner auf diesem Rechner ────────────────────────
// Diese Suche fällt beim Klick auf „Installieren" — also unmittelbar bevor die
// Klickbox-Seite gezeigt wird. Sie sucht in drei Stufen:
//   1. antwortet auf einem der bekannten Ports ein Server?
//   2. liegt das Programm in einem der üblichen Linux-Ordner?
//   3. wenn 1 und 2 nichts hergeben: ein einziger Durchgang durch den Home-Ordner.
// Aus der Konfiguration eines gefundenen Programms werden Modellordner herausgelesen.
// Genommen wird ein Ordner nur, wenn er existiert und Modelldateien darin liegen —
// kein Schema wird vorausgesetzt, nichts erraten.

struct EngineFund {
    QString anzeige;             // so, wie es im Fenster steht
    QString schlüssel;           // llama | strata | ollama | lmstudio
    bool installiert = false;
    QString fundArt;             // Standardordner | Paket | Home-Suche
    QStringList pfade;           // Fundorte auf diesem Rechner
    bool läuft = false;
    QString adresse;             // die Adresse, die wirklich geantwortet hat
    QStringList modellOrdner;    // Standardort und aus der Konfiguration
    bool wählbar = true;         // darf als Engine gewählt werden
};

// Die üblichen Linux-Ordner des jeweiligen Programms.
QStringList programmOrdnerFuer(const QString &schlüssel, QString *fundArt)
{
    const QString heim = QDir::homePath();
    if (schlüssel == QLatin1String("llama")) {
        *fundArt = QStringLiteral("Standardordner");
        return { QStringLiteral("/usr/bin/llama-server"), QStringLiteral("/bin/llama-server"),
                 QStringLiteral("/usr/local/bin/llama-server"),
                 heim + QStringLiteral("/.local/bin/llama-server"),
                 heim + QStringLiteral("/bin/llama-server") };
    }
    if (schlüssel == QLatin1String("strata")) {
        *fundArt = QStringLiteral("Standardordner");
        return { heim + QStringLiteral("/.local/bin/strata"),
                 heim + QStringLiteral("/.local/share/strata/terminal/current"),
                 QStringLiteral("/usr/bin/strata"), QStringLiteral("/usr/local/bin/strata") };
    }
    if (schlüssel == QLatin1String("ollama")) {
        *fundArt = QStringLiteral("Standardordner");
        return { QStringLiteral("/usr/bin/ollama"), QStringLiteral("/bin/ollama"),
                 QStringLiteral("/usr/local/bin/ollama"), QStringLiteral("/usr/share/ollama"),
                 heim + QStringLiteral("/.local/bin/ollama"), heim + QStringLiteral("/.ollama") };
    }
    *fundArt = QStringLiteral("Standardordner");
    return { heim + QStringLiteral("/.lmstudio"), heim + QStringLiteral("/.lms/bin/lms"),
             heim + QStringLiteral("/.local/bin/lms"), QStringLiteral("/usr/local/bin/lms") };
}

// Die Ports, auf denen das Programm voreingestellt antwortet. llama-server hört ohne
// Angabe auf 9931 — Horst klopft auf 8080, deshalb werden beide gefragt.
QStringList programmPortsFuer(const QString &schlüssel)
{
    if (schlüssel == QLatin1String("llama"))
        return { QStringLiteral("http://127.0.0.1:8080"), QStringLiteral("http://127.0.0.1:9931") };
    if (schlüssel == QLatin1String("strata"))
        return { QStringLiteral("http://127.0.0.1:8080") };
    if (schlüssel == QLatin1String("ollama"))
        return { QStringLiteral("http://127.0.0.1:11434") };
    return { QStringLiteral("http://localhost:1234") };
}

// Die Ordner, in denen das Programm seine Konfiguration hat.
QStringList konfigOrdnerFuer(const QString &schlüssel)
{
    const QString heim = QDir::homePath();
    if (schlüssel == QLatin1String("llama"))
        return { heim + QStringLiteral("/.config/llama"), QStringLiteral("/usr/share/llama") };
    if (schlüssel == QLatin1String("strata"))
        return { heim + QStringLiteral("/.local/share/strata"), heim + QStringLiteral("/.config/strata") };
    if (schlüssel == QLatin1String("ollama"))
        return { heim + QStringLiteral("/.ollama"), QStringLiteral("/usr/share/ollama/.ollama") };
    return { heim + QStringLiteral("/.lmstudio"), heim + QStringLiteral("/.lms") };
}

// Der Standard-Modellordner des Programms — dieselbe Zuordnung, die die Routine benutzt.
QString standardModellOrdnerFuer(const QString &schlüssel)
{
    const QString heim = QDir::homePath();
    if (schlüssel == QLatin1String("llama"))
        return QStringLiteral("/usr/share/llama/models");
    if (schlüssel == QLatin1String("strata"))
        return heim + QStringLiteral("/.local/share/strata");
    if (schlüssel == QLatin1String("ollama"))
        return QStringLiteral("/usr/share/ollama/.ollama/models");
    return heim + QStringLiteral("/.lmstudio/models");
}

// Liegt in diesem Ordner eine Modelldatei? Nur dann gilt ein Ordner als Modellordner.
bool modelldateienDa(const QString &ordner)
{
    QDir basis(ordner);
    return !basis.entryList({QStringLiteral("*.gguf"), QStringLiteral("*.safetensors"),
                             QStringLiteral("*.ggml")}, QDir::Files).isEmpty();
}

// Konfigurationsdateien in diesem Ordner, bis drei Ebenen tief, nur kleine Textdateien.
QStringList konfigDateienIm(const QString &ordner, int ebene)
{
    QDir basis(ordner);
    if (!basis.exists() || ebene < 0)
        return {};
    QStringList dateien = basis.entryList({QStringLiteral("*.json"), QStringLiteral("*.toml"),
                                           QStringLiteral("*.yaml"), QStringLiteral("*.yml"),
                                           QStringLiteral("*.ini"), QStringLiteral("*.conf"),
                                           QStringLiteral("*.env")}, QDir::Files);
    const QStringList unterordner = basis.entryList(QDir::Dirs | QDir::NoDotAndDotDot);
    for (const QString &unter : unterordner) {
        if (unter.compare(QLatin1String("models"), Qt::CaseInsensitive) == 0)
            continue;                      // der Modellordner selbst enthält keine Konfiguration
        dateien += konfigDateienIm(basis.filePath(unter), ebene - 1);
    }
    return dateien;
}

// Pfade aus einer Konfigurationsdatei herauslesen. Genommen wird nur, was als
// absoluter Pfad dasteht und Modelldateien enthält — ein Pfad auf eine Datei zählt
// über seinen Ordner (eine Konfiguration nennt oft die Modelldatei, nicht den Ordner).
QStringList modellOrdnerAusDatei(const QString &dateiPfand)
{
    QFile datei(dateiPfand);
    if (!datei.open(QIODevice::ReadOnly | QIODevice::Text))
        return {};
    const QString inhalt = QString::fromUtf8(datei.read(200000));
    datei.close();

    static const QRegularExpression pfad(
        QStringLiteral("/[A-Za-z0-9._-]+(?:/[A-Za-z0-9._-]+)+"));
    QStringList gefunden;
    QRegularExpressionMatchIterator es = pfad.globalMatch(inhalt);
    while (es.hasNext()) {
        const QString kandidat = es.next().captured(0);
        if (kandidat.startsWith(QStringLiteral("/usr/bin")) || kandidat.startsWith(QStringLiteral("/bin"))
            || kandidat.startsWith(QStringLiteral("/etc")) || kandidat.startsWith(QStringLiteral("/proc"))
            || kandidat.startsWith(QStringLiteral("/sys")) || kandidat.startsWith(QStringLiteral("/dev"))
            || kandidat.startsWith(QStringLiteral("/tmp")))
            continue;
        QString ordner = kandidat;
        if (!QFileInfo(ordner).isDir()) {
            // Genannt wird oft die Modelldatei selbst (…/flux-2-klein-9b-Q6_K.gguf) —
            // ihr Ordner ist gemeint, und ein Pfad ohne Modellendung zählt nicht.
            if (!ordner.endsWith(QLatin1String(".gguf")) && !ordner.endsWith(QLatin1String(".safetensors"))
                && !ordner.endsWith(QLatin1String(".ggml")))
                continue;
            ordner = QFileInfo(ordner).absolutePath();
        }
        if (!QFileInfo(ordner).isDir() || !modelldateienDa(ordner))
            continue;
        if (!gefunden.contains(ordner))
            gefunden << ordner;
    }
    return gefunden;
}

// Ein einziger Durchgang durch den Home-Ordner, wenn die üblichen Ordner nichts
// hergeben. Sucht ausführbare Programme und die bekannten Datenordner.
QStringList homeDurchsuch(const QString &heim)
{
    QProcess finder;
    const QStringList argumente{
        heim, QStringLiteral("-xdev"), QStringLiteral("-type"), QStringLiteral("f"),
        QStringLiteral("-perm"), QStringLiteral("-u+x"), QStringLiteral("("),
        QStringLiteral("-name"), QStringLiteral("llama-server"),
        QStringLiteral("-o"), QStringLiteral("-name"), QStringLiteral("llama-server.exe"),
        QStringLiteral("-o"), QStringLiteral("-name"), QStringLiteral("strata"),
        QStringLiteral("-o"), QStringLiteral("-name"), QStringLiteral("ollama"),
        QStringLiteral("-o"), QStringLiteral("-name"), QStringLiteral("lms"),
        QStringLiteral("-o"), QStringLiteral("-name"), QStringLiteral("lmstudio"),
        QStringLiteral("-o"), QStringLiteral("-name"), QStringLiteral("lm-studio"),
        QStringLiteral("-o"), QStringLiteral("-name"), QStringLiteral("sd-cli"),
        QStringLiteral(")"), QStringLiteral("-print")};
    finder.start(QStringLiteral("find"), argumente);

    // Der Durchgang kann dauern. Warten in kurzen Runden, damit das Fenster dabei
    // ansprechbar bleibt und sein Hinweis wirklich zu sehen ist — mit einer Grenze nach
    // oben, damit ein hängender Durchgang das Fenster nicht für immer festsetzt.
    int runden = 0;
    while (finder.state() != QProcess::NotRunning && !finder.waitForFinished(1000)) {
        ++runden;
        if (runden >= 600) {              // zehn Minuten: abbrechen und weitermachen
            finder.kill();
            finder.waitForFinished(2000);
            break;
        }
        QApplication::processEvents();
    }

    const QString ausgabe = QString::fromUtf8(finder.readAllStandardOutput());
    finder.deleteLater();
    return ausgabe.trimmed().split(QLatin1Char('\n'), Qt::SkipEmptyParts);
}

// Der Name des Nutzers, der dieses Programm startet — aus der Nutzerdatenbank, nicht
// ausgedacht: auf Hans' Rechner heißt der Ordner home/hans und nicht home/hubi.
QString benutzerName()
{
    if (const passwd *eintrag = getpwuid(getuid()))
        return QString::fromUtf8(eintrag->pw_name);
    const QString ausDerUmgebung = qEnvironmentVariable("USER");
    return ausDerUmgebung.isEmpty() ? QStringLiteral("benutzer") : ausDerUmgebung;
}

// Alle Ordner, die dieser Nutzer im laufenden Betrieb sein Eigen nennt: sein Home und
// jeder Ordner home/<nutzer> auf einem echten, eingehängten Datenträger ohne eigenes
// System. Wer seine Modelle und Programme auf einer zweiten Platte hat, wird dort auch
// gefunden. Ausgenommen sind ein Datenträger, der schon unter einem anderen Fundort zu
// sehen ist (dasselbe Gerät), und jeder Datenträger, der eine eigene Linux-Installation
// trägt — sind mehrere Linuxe installiert, zählt nur der des laufenden Betriebs.
QStringList suchOrdner()
{
    const QString name = benutzerName();
    QStringList wurzeln;
    QSet<qint64> geräte;
    const auto hinzufuegen = [&wurzeln, &geräte](const QString &ordner) {
        struct stat eintrag;
        if (stat(ordner.toLocal8Bit().constData(), &eintrag) != 0 || !S_ISDIR(eintrag.st_mode))
            return;
        if (geräte.contains(static_cast<qint64>(eintrag.st_dev)))
            return;
        geräte.insert(static_cast<qint64>(eintrag.st_dev));
        wurzeln << QDir::cleanPath(ordner);
    };

    hinzufuegen(QDir::homePath());

    QFile einhaengungen(QStringLiteral("/proc/mounts"));
    if (einhaengungen.open(QIODevice::ReadOnly | QIODevice::Text)) {
        const QString inhalt = QString::fromUtf8(einhaengungen.readAll());
        einhaengungen.close();
        static const QStringList unecht{
            "proc", "sysfs", "devtmpfs", "tmpfs", "devpts", "cgroup", "cgroup2", "pstore",
            "securityfs", "debugfs", "tracefs", "configfs", "fusectl", "mqueue", "bpf",
            "autofs", "binfmt_misc", "ramfs", "nsfs", "overlay", "squashfs", "iso9660", "udf"};
        for (const QString &zeile : inhalt.split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
            const QStringList felder = zeile.split(QLatin1Char(' '), Qt::SkipEmptyParts);
            if (felder.size() < 3)
                continue;
            if (unecht.contains(felder[2]))
                continue;
            QString ziel = felder[1];
            ziel.replace(QStringLiteral("\\040"), QStringLiteral(" "));   // Leerzeichen im Einhängenamen
            // Ein Datenträger, der eine eigene Linux-Installation trägt, ist ein anderes
            // Betriebsystem: seine home/<nutzer> ist das Home eines anderen Betriebs und
            // wird nicht durchsucht. Entschieden wird an der Datei, die eine Installation
            // selbst ausweist — /etc/os-release —, nichts wird aus Ordnernamen geraten.
            // Der Datenträger des laufenden Betriebs ist schon über sein Gerät ausgenommen.
            if (QFileInfo(ziel + QStringLiteral("/etc/os-release")).exists())
                continue;
            hinzufuegen(ziel + QStringLiteral("/home/") + name);
        }
    }
    return wurzeln;
}

// Die Portnummer einer Adresse wie http://127.0.0.1:8080.
QString portVon(const QString &basis)
{
    return QString::number(QUrl(basis).port(80));
}

// Wer auf diesem Port lauscht: die Befehlszeile des Prozesses, nachgelesen über ss und
// /proc/<pid>/cmdline. Leer, wenn dort nichts lauscht oder der Prozess nicht zu lesen ist.
QString lauscherBefehl(const QString &port)
{
    QProcess ss;
    ss.start(QStringLiteral("ss"), {QStringLiteral("-Htlnp")});
    if (!ss.waitForFinished(3000)) {
        ss.kill();
        ss.waitForFinished(1000);
        ss.deleteLater();
        return QString();
    }
    const QString ausgabe = QString::fromUtf8(ss.readAllStandardOutput());
    ss.deleteLater();
    static const QRegularExpression pidReg(QStringLiteral("pid=([0-9]+)"));
    for (const QString &zeile : ausgabe.split(QLatin1Char('\n'), Qt::SkipEmptyParts)) {
        const QStringList felder = zeile.split(QLatin1Char(' '), Qt::SkipEmptyParts);
        if (felder.size() < 4 || !felder[3].endsWith(QLatin1Char(':') + port))
            continue;
        const QRegularExpressionMatch treffer = pidReg.match(zeile);
        if (!treffer.hasMatch())
            continue;
        QFile befehl(QStringLiteral("/proc/%1/cmdline").arg(treffer.captured(1)));
        if (!befehl.open(QIODevice::ReadOnly))
            continue;
        const QStringList brocken = QString::fromUtf8(befehl.read(4096)).split(QLatin1Char('\0'), Qt::SkipEmptyParts);
        befehl.close();
        return brocken.join(QLatin1Char(' '));
    }
    return QString();
}

// Zu welchem Programm ein lauschender Prozess gehört. Zuerst entscheidet der Name des
// aufgerufenen Programms selbst; erst danach wird der ganze Befehl nach Programmnamen
// durchsucht — Strata läuft zum Beispiel als python …/serve/server.py --engine strata.
// llama.cpp wird zuletzt gesucht, weil andere Programme auf ihm aufsetzen. Ein Port
// gehört damit zu höchstens einem Programm: die Portliste ist kein Beweis.
QString engineDesLauschers(const QString &befehl)
{
    if (befehl.isEmpty())
        return QString();
    const QStringList brocken = befehl.split(QLatin1Char(' '), Qt::SkipEmptyParts);
    const QString programm = brocken.isEmpty() ? QString() : QFileInfo(brocken.first()).fileName().toLower();
    if (programm == QLatin1String("llama-server")) return QStringLiteral("llama");
    if (programm == QLatin1String("strata"))       return QStringLiteral("strata");
    if (programm == QLatin1String("ollama"))       return QStringLiteral("ollama");
    if (programm == QLatin1String("lms") || programm == QLatin1String("lmstudio")
        || programm == QLatin1String("lm-studio")) return QStringLiteral("lmstudio");

    const QString text = befehl.toLower();
    if (text.contains(QStringLiteral("strata")))   return QStringLiteral("strata");
    if (text.contains(QStringLiteral("ollama")))   return QStringLiteral("ollama");
    if (text.contains(QStringLiteral("lmstudio")) || text.contains(QStringLiteral("lm-studio")))
        return QStringLiteral("lmstudio");
    if (text.contains(QStringLiteral("llama")))    return QStringLiteral("llama");
    return QString();
}

// Antwortet dieser Port, und wem gehört der Lauscher? Rückgabe: leer = dort antwortet
// nichts; „nicht zuzuordnen" = ein Server antwortet, aber kein bekanntes Programm ist als
// sein Eigentümer zu erkennen; sonst der Schlüssel des Programms, dem er gehört.
QString portBesitzer(QNetworkAccessManager &verwalter, const QString &basis)
{
    if (!portAntwortet(verwalter, basis + QStringLiteral("/v1/models")))
        return QString();
    const QString besitzer = engineDesLauschers(lauscherBefehl(portVon(basis)));
    return besitzer.isEmpty() ? QStringLiteral("nicht zuzuordnen") : besitzer;
}

// Der Home-Durchgang wird nur einmal gegangen, auch wenn Engine-Suche und Bildersuche
// ihn beide brauchen: der Vorrat merkt sich die Funde je durchsuchter Wurzel.
struct HomeVorrat {
    QHash<QString, QStringList> proWurzel;
    // Die Meldefunktion des Fensters: sie wird gerufen, bevor ein Durchgang durch eine
    // Wurzel anfängt — dort steht, dass es jetzt einen Augenblick dauert.
    std::function<void(const QString &wurzel)> meldung;
};

QStringList homeFundeFuer(HomeVorrat *vorrat, const QString &wurzel)
{
    if (!vorrat->proWurzel.contains(wurzel)) {
        if (vorrat->meldung)
            vorrat->meldung(wurzel);
        vorrat->proWurzel.insert(wurzel, homeDurchsuch(wurzel));
    }
    return vorrat->proWurzel.value(wurzel);
}

QVector<EngineFund> enginesuchen(QString *nichtZugeordnet, HomeVorrat *vorrat)
{
    struct Angebot {
        const char *anzeige;
        const char *schluessel;
    };
    static const Angebot angebote[] = {
        {"llama.cpp", "llama"}, {"Strata", "strata"}, {"Ollama", "ollama"}, {"LM Studio", "lmstudio"},
    };

    QVector<EngineFund> funde;

    // Stufe 1: liegt das Programm in einem der üblichen Ordner?
    for (const Angebot &angebot : angebote) {
        EngineFund fund;
        fund.anzeige = QString::fromLatin1(angebot.anzeige);
        fund.schlüssel = QString::fromLatin1(angebot.schluessel);

        QString fundArt;
        const QStringList orte = programmOrdnerFuer(fund.schlüssel, &fundArt);
        for (const QString &ort : orte) {
            if (QFileInfo::exists(ort))
                fund.pfade << ort;
        }
        if (fund.schlüssel == QLatin1String("llama")) {
            // Die Paketnamen sind über die Ubuntu-Fassungen hinweg verschieden; gefunden wird
            // das, was es auf diesem Rechner wirklich gibt.
            static const QStringList engineNamen = {QStringLiteral("llama.cpp"),
                                                    QStringLiteral("llama.cpp-tools")};
            for (const QString &name : engineNamen) {
                if (!paketDa(name))
                    continue;
                fund.installiert = true;
                fund.fundArt = QStringLiteral("Paket %1").arg(name);
                break;
            }
        }
        if (!fund.pfade.isEmpty()) {
            fund.installiert = true;
            if (fund.fundArt.isEmpty())
                fund.fundArt = fundArt;
        }

        funde.append(fund);
    }

    // Stufe 2: in den üblichen Ordnern ist nichts installiert — ein einziger Durchgang
    // durch die Home-Ordner dieses Nutzers. Ein Server, der auf einem Port antwortet, ist
    // kein gefundenes Programm und ersetzt diesen Durchgang nicht.
    bool etwasInstalliert = false;
    for (const EngineFund &fund : funde) {
        if (fund.installiert)
            etwasInstalliert = true;
    }
    if (!etwasInstalliert) {
        for (const QString &wurzel : suchOrdner()) {
            const QStringList homeFunde = homeFundeFuer(vorrat, wurzel);
            for (EngineFund &fund : funde) {
                const QString gesuch = fund.schlüssel == QLatin1String("llama") ? QStringLiteral("llama-server")
                                   : fund.schlüssel == QLatin1String("lmstudio") ? QStringLiteral("lmstudio")
                                   : fund.schlüssel;
                for (const QString &ort : homeFunde) {
                    if (QFileInfo(ort).fileName() == gesuch && !fund.pfade.contains(ort))
                        fund.pfade << ort;
                }
                if (!fund.pfade.isEmpty()) {
                    fund.installiert = true;
                    if (fund.fundArt.isEmpty())
                        fund.fundArt = QStringLiteral("Home-Suche in %1").arg(wurzel);
                }
            }
        }
    }

    // Stufe 3: antwortet auf einem der Ports ein Server, gehört er auch diesem Programm?
    // Gefragt wird der lauschende Prozess — dieselbe Portnummer von zwei Programmen zu
    // benutzen (llama.cpp und Strata auf 8080) macht zwei Engines nicht zu zwei Servern.
    for (EngineFund &fund : funde) {
        for (const QString &basis : programmPortsFuer(fund.schlüssel)) {
            QNetworkAccessManager verwalter;
            const QString besitzer = portBesitzer(verwalter, basis);
            if (besitzer == fund.schlüssel) {
                fund.läuft = true;
                fund.adresse = basis;
                break;
            }
            if (besitzer == QLatin1String("nicht zuzuordnen") && nichtZugeordnet && nichtZugeordnet->isEmpty())
                *nichtZugeordnet = basis;
        }
        if (fund.läuft || fund.schlüssel != QLatin1String("strata"))
            continue;
        // Strata sagt selbst, welche Adresse es bedient.
        const QString meldung = laufAusgeben(QStringLiteral("strata"),
                                             {QStringLiteral("launch"), QStringLiteral("--status")}, 3000);
        static const QRegularExpression adresse(QStringLiteral("https?://[0-9A-Za-z_.:-]+"));
        const QRegularExpressionMatch treffer = adresse.match(meldung);
        if (!treffer.hasMatch())
            continue;
        const QString basis = treffer.captured(0);
        QNetworkAccessManager verwalter;
        if (portAntwortet(verwalter, basis + QStringLiteral("/v1/models"))) {
            fund.läuft = true;
            fund.adresse = basis;
        }
    }

    // Modellordner: der Standardort des Programms, was seine Konfiguration nennt, und was
    // in den Ordnern steht, in denen das Programm selbst gefunden wurde. Ein Programm aus
    // einem ausgepackten Quellordner legt seine Konfiguration neben sich (Strata zum
    // Beispiel strata-<fassung>.json neben bin/strata), nicht unter ~/.local/share —
    // deshalb werden Ordner des Programms und sein Elternordner gelesen, aber nur eine
    // Ebene tief: der Quellbaum darunter ist keine Konfiguration.
    for (EngineFund &fund : funde) {
        if (!fund.installiert && !fund.läuft)
            continue;
        const QString standard = standardModellOrdnerFuer(fund.schlüssel);
        if (QFileInfo(standard).isDir() && modelldateienDa(standard))
            fund.modellOrdner << standard;

        QStringList nebenordner;
        for (const QString &ort : fund.pfade) {
            QString vater = QFileInfo(ort).absolutePath();
            for (int stufe = 0; stufe < 2 && !vater.isEmpty() && nebenordner.size() < 6; ++stufe) {
                if (!nebenordner.contains(vater))
                    nebenordner << vater;
                vater = QFileInfo(vater).absolutePath();
            }
        }

        const QList<QPair<QString, int>> zuLesen = [fund, &nebenordner] {
            QList<QPair<QString, int>> liste;
            for (const QString &ordner : konfigOrdnerFuer(fund.schlüssel))
                liste.append({ordner, 3});
            for (const QString &ordner : nebenordner)
                liste.append({ordner, 0});
            return liste;
        }();
        for (const QPair<QString, int> &ort : zuLesen) {
            for (const QString &datei : konfigDateienIm(ort.first, ort.second)) {
                for (const QString &ordner : modellOrdnerAusDatei(datei)) {
                    if (!fund.modellOrdner.contains(ordner))
                        fund.modellOrdner << ordner;
                }
            }
        }
    }

    return funde;
}

QString groessenAngabe(qint64 byte);   // weiter unten: Größen so ausschreiben, wie ein Mensch liest

// ── Bild-Erzeugung: dieselbe Suchweise wie bei den Engines ────────────────────────
// Erst nachsehen, was auf diesem Rechner schon ist — ein gebautes sd-cli und die
// FLUX-Modelle mit ihrem Ordner. Ein Fund wird benutzt: gebaut und geladen wird nur,
// was fehlt. Die Ordner werden aus den Dateien gelesen, die von einer Bild-Erzeugung
// erzählen (Merker der Routine, Maschinenblock des Umschalters, Startdateien des
// Nutzers), nichts wird aus Ordnernamen geraten.

// Die üblichen Orte eines sd-cli — dieselben, die auch die Routine durchgeht.
QStringList sdCliOrte()
{
    const QString heim = QDir::homePath();
    return {QStringLiteral("/usr/bin/sd-cli"), QStringLiteral("/usr/local/bin/sd-cli"),
            heim + QStringLiteral("/.local/bin/sd-cli"), heim + QStringLiteral("/bin/sd-cli"),
            heim + QStringLiteral("/.local/share/horsti/stable-diffusion.cpp/build/bin/sd-cli")};
}

// Dateien, die von einer Bild-Erzeugung auf diesem Rechner erzählen.
QStringList bildKonfigDateien(const QString &wurzel)
{
    QStringList dateien{wurzel + QStringLiteral("/.local/share/horsti/flux_eingerichtet.json"),
                        wurzel + QStringLiteral("/.local/share/horsti/flux-umschalter.sh")};
    QProcess finder;
    finder.start(QStringLiteral("find"), {wurzel, QStringLiteral("-xdev"), QStringLiteral("-maxdepth"), QStringLiteral("3"),
                                          QStringLiteral("-type"), QStringLiteral("f"),
                                          QStringLiteral("-iname"), QStringLiteral("*flux*.sh"),
                                          QStringLiteral("-print")});
    // Wieder in kurzen Runden, damit das Fenster ansprechbar bleibt; abgebrochen wird
    // nach zwanzig Sekunden — für drei Ebenen ist das mehr als genug.
    int runden = 0;
    while (finder.state() != QProcess::NotRunning && !finder.waitForFinished(1000)) {
        ++runden;
        if (runden >= 20) {
            finder.kill();
            finder.waitForFinished(1000);
            break;
        }
        QApplication::processEvents();
    }
    const QStringList zeilen = QString::fromUtf8(finder.readAllStandardOutput())
                                   .trimmed().split(QLatin1Char('\n'), Qt::SkipEmptyParts);
    for (const QString &zeile : zeilen) {
        if (!dateien.contains(zeile))
            dateien << zeile;
    }
    finder.deleteLater();
    return dateien;
}

// Dateien mit diesem Muster in diesem Ordner, bis <ebene> Stufen tief.
QStringList dateienMitMuster(const QString &ordner, const QString &muster, int ebene)
{
    QDir basis(ordner);
    if (!basis.exists() || ebene < 0)
        return {};
    QStringList treffer = basis.entryList({muster}, QDir::Files);
    for (QString &trefferName : treffer)
        trefferName = basis.filePath(trefferName);
    const QStringList unter = basis.entryList(QDir::Dirs | QDir::NoDotAndDotDot);
    for (const QString &u : unter)
        treffer += dateienMitMuster(basis.filePath(u), muster, ebene - 1);
    return treffer;
}

// Die FLUX-Ordner eines Modellordners: er selbst, wenn er schon ein FLUX-Ordner ist,
// und seine Unterordner flux-*.
QStringList fluxOrdnerIm(const QString &ordner)
{
    QStringList orte;
    if (QFileInfo(ordner).fileName().startsWith(QLatin1String("flux-")))
        orte << QDir::cleanPath(ordner);
    QDir basis(ordner);
    const QStringList unter = basis.entryList({QStringLiteral("flux-*")}, QDir::Dirs | QDir::NoDotAndDotDot);
    for (const QString &u : unter)
        orte << basis.filePath(u);
    return orte;
}

struct FluxFund {
    bool cliGefunden = false;
    QString cliPfad;                 // das gefundene sd-cli
    QString cliFundArt;              // üblicher Ordner | Home-Suche in …
    QStringList modellOrdner;        // Ordner, die eine Bild-Erzeugung nannte
    QStringList fluxOrdner;          // die FLUX-Ordner darin
    QString grundOrdner;             // der Ordner, in dem ein FLUX-Ordner liegt
    QStringList modelle;             // gefundene Bauteile, eine Zeile je Bauteil
    QStringList fehlend;             // was für FLUX.3 noch geholt werden müsste
    qint64 fehlendByte = 0;
    bool flux2Da = false;            // eine FLUX.2-Bestückung liegt komplett — nutzbar
    bool flux3Da = false;            // eine FLUX.3-Bestückung liegt komplett
    QString diffusionsPfad;          // die Funddatei selbst: sie sagt, wo die Modelle liegen
};

// Der Grundordner, der der Einrichtungsroutine genannt wird: die Ebene über dem Ordner, in
// dem die Funddatei liegt. Die Routine hängt den FLUX-Ordner (flux-3-image-klein |
// flux-2-klein-9b) selbst daran — liegt die Datei schon in so einem FLUX-Ordner, wird eine
// Ebene zurückgegangen, sonst würden die Modelle doppelt untergeschoben.
QString fluxGrundAusDatei(const QString &datei)
{
    QString ordner = QDir::cleanPath(QFileInfo(datei).absolutePath());
    if (QFileInfo(ordner).fileName().startsWith(QLatin1String("flux-")))
        ordner = QDir::cleanPath(QFileInfo(ordner).absolutePath());
    return ordner;
}

// Welche Bauteile in diesen Suchorten schon liegen und was für den Standard FLUX.3 noch zu
// holen wäre. Steht als eigene Funktion da, weil dasselbe Muster im Fenster noch einmal auf
// einen Ordner angewendet wird, den der Nutzer von Hand gewählt hat (siehe bildOrdnerPruefen).
void fluxBauteileIn(FluxFund *f, const QStringList &suchorte)
{
    struct Rolle {
        const char *anzeige;
        const char *muster;
    };
    static const Rolle rollen[] = {
        {"FLUX.3-Diffusion", "flux3-image-klein-*.gguf"},
        {"FLUX.3-Textencoder", "Qwen3VL-4B-Instruct-*.gguf"},
        {"FLUX.3-Vision-Stück", "mmproj-Qwen3VL-4B-*.gguf"},
        {"FLUX.2-Diffusion", "flux-2-klein-9b-*.gguf"},
        {"FLUX.2-Textencoder", "qwen_3_8b*.safetensors"},
        {"VAE", "flux2-vae.safetensors"},
    };
    bool da[sizeof(rollen) / sizeof(rollen)] = {};
    for (int i = 0; i < int(sizeof(rollen) / sizeof(rollen)); ++i) {
        for (const QString &ort : suchorte) {
            const QStringList treffer = dateienMitMuster(ort, QString::fromLatin1(rollen[i].muster), 2);
            if (treffer.isEmpty())
                continue;
            da[i] = true;
            const qint64 byte = QFileInfo(treffer.first()).size();
            f->modelle << QStringLiteral("   %1: %2 (%3)").arg(QString::fromLatin1(rollen[i].anzeige),
                                                               QFileInfo(treffer.first()).fileName(),
                                                               groessenAngabe(byte));
            // Die Diffusionsdatei merkt sich die Funktion, weil daraus der Ordner genommen
            // wird, der der Einrichtungsroutine genannt wird (i = 0 für FLUX.3, i = 3 für FLUX.2).
            if ((i == 0 || i == 3) && f->diffusionsPfad.isEmpty())
                f->diffusionsPfad = treffer.first();
            break;
        }
    }
    f->flux2Da = da[3] && da[4] && da[5];
    f->flux3Da = da[0] && da[1] && da[2] && da[5];

    // Was für den Standard FLUX.3 noch fehlt, mit gemessenen Größen (Huggingface,
    // 8.11.2026). Die VAE ist bei FLUX.2 schon da, wenn sie dort liegt.
    struct Standard {
        int rolle;
        const char *name;
        qint64 byte;
    };
    static const Standard standardDateien[] = {
        {0, "flux3-image-klein-Q6_K.gguf", 4874083520LL},
        {1, "Qwen3VL-4B-Instruct-Q8_0.gguf", 4280406144LL},
        {2, "mmproj-Qwen3VL-4B-Instruct-F16.gguf", 836180256LL},
        {5, "flux2-vae.safetensors", 336211292LL},
    };
    for (const Standard &s : standardDateien) {
        if (da[s.rolle])
            continue;
        f->fehlend << QStringLiteral("%1 (%2)").arg(QString::fromLatin1(s.name), groessenAngabe(s.byte));
        f->fehlendByte += s.byte;
    }
}

// engineFunde sind die Funde der Engine-Suche: ihr Modellordner wird mit durchsucht,
// denn die Bild-Modelle liegen bei Hans genau dort, wo die Engine ihre Modelle hat.
FluxFund fluxsuchen(HomeVorrat *vorrat, const QVector<EngineFund> &engineFunde)
{
    FluxFund f;

    // Stufe 1: die üblichen Ordner.
    for (const QString &ort : sdCliOrte()) {
        if (QFileInfo(ort).isFile() && QFileInfo(ort).isExecutable()) {
            f.cliGefunden = true;
            f.cliPfad = ort;
            f.cliFundArt = QStringLiteral("üblicher Ordner");
            break;
        }
    }
    // Stufe 2: Home-Durchgang, wenn in den üblichen Ordnern nichts ist.
    if (!f.cliGefunden) {
        for (const QString &wurzel : suchOrdner()) {
            for (const QString &ort : homeFundeFuer(vorrat, wurzel)) {
                if (QFileInfo(ort).fileName() != QLatin1String("sd-cli") || !QFileInfo(ort).isExecutable())
                    continue;
                f.cliGefunden = true;
                f.cliPfad = ort;
                f.cliFundArt = QStringLiteral("Home-Suche in %1").arg(wurzel);
                break;
            }
            if (f.cliGefunden)
                break;
        }
    }

    // Stufe 3: Modellordner aus den Dateien, die von einer Bild-Erzeugung erzählen, und
    // aus dem, was die Engine-Suche schon als Modellordner gefunden hat.
    for (const QString &wurzel : suchOrdner()) {
        for (const QString &datei : bildKonfigDateien(wurzel)) {
            for (const QString &ordner : modellOrdnerAusDatei(datei)) {
                if (!f.modellOrdner.contains(ordner))
                    f.modellOrdner << ordner;
            }
        }
    }
    for (const EngineFund &fund : engineFunde) {
        for (const QString &ordner : fund.modellOrdner) {
            if (!f.modellOrdner.contains(ordner))
                f.modellOrdner << ordner;
        }
    }
    for (const QString &ordner : f.modellOrdner) {
        for (const QString &ort : fluxOrdnerIm(ordner)) {
            if (!f.fluxOrdner.contains(ort))
                f.fluxOrdner << ort;
        }
    }

    // Der Grundordner, den die Routine als bild_ordner braucht: sie hängt den FLUX-Ordner
    // (flux-3-image-klein | flux-2-klein-9b) daran, also wird der Vater genommen, wenn
    // der gefundene Ordner selbst schon ein FLUX-Ordner ist.
    QStringList gründe;
    const auto grund = [&gründe](const QString &ordner) {
        const QString sauber = QDir::cleanPath(ordner);
        const QString vater = QFileInfo(sauber).fileName().startsWith(QLatin1String("flux-"))
                                  ? QFileInfo(sauber).absolutePath() : sauber;
        if (!vater.isEmpty() && QFileInfo(vater).isDir() && !gründe.contains(vater))
            gründe << vater;
    };
    for (const QString &ort : f.fluxOrdner)
        grund(ort);
    for (const QString &ort : f.modellOrdner)
        grund(ort);
    if (!gründe.isEmpty())
        f.grundOrdner = gründe.first();

    // Stufe 4: welche Bauteile schon liegen. Ein Fund anderer Güte (andere
    // Quantisierung desselben Modells) zählt als vorhanden.
    fluxBauteileIn(&f, f.fluxOrdner.isEmpty() ? f.modellOrdner : f.fluxOrdner);
    // Aus der Funddatei selbst wird der Grundordner genommen, falls die Suche oben
    // keinen nennen konnte: die Modelle liegen oft eine Ebene über dem FLUX-Ordner.
    if (f.grundOrdner.isEmpty() && !f.diffusionsPfad.isEmpty()) {
        const QString vater = fluxGrundAusDatei(f.diffusionsPfad);
        if (QFileInfo(vater).isDir())
            f.grundOrdner = vater;
    }
    return f;
}

// Ollama und LM Studio werden erkannt, aber nie installiert (E14).
bool fremdeEngine(const QString &schlüssel)
{
    return schlüssel == QLatin1String("ollama") || schlüssel == QLatin1String("lmstudio");
}

// Was die Suche im Fenster zeigt — eine Zeile pro Programm, auch für nicht Gefundenes.
QString fundTextFuer(const EngineFund &fund)
{
    QStringList zeilen;
    if (fund.installiert) {
        QString zeile = QStringLiteral("%1 ist installiert").arg(fund.anzeige);
        if (!fund.pfade.isEmpty())
            zeile += QStringLiteral(" — %1: %2").arg(fund.fundArt, fund.pfade.first());
        if (fund.pfade.size() > 1)
            zeile += QStringLiteral(" (und %1 weitere Fundorte)").arg(fund.pfade.size() - 1);
        zeilen << zeile;
    } else {
        zeilen << QStringLiteral("%1 ist nicht installiert").arg(fund.anzeige);
    }
    if (fund.läuft)
        zeilen << QStringLiteral("%1 läuft — Server antwortet auf %2").arg(fund.anzeige, fund.adresse);
    else
        zeilen << QStringLiteral("%1 läuft nicht").arg(fund.anzeige);
    if (!fund.modellOrdner.isEmpty())
        zeilen << QStringLiteral("Modellordner aus der Konfiguration: %1").arg(fund.modellOrdner.join(QStringLiteral(", ")));
    return zeilen.join(QStringLiteral("\n"));
}

// ── Fortschrittsbalken: Bytes und Restzeit ──────────────────────────────────────
// Die Zahlen kommen aus dem Bericht der Einrichtungsroutine (übertragene Bytes), nicht
// aus einer nachgeschlagenen Paketgröße: die hängt an der Version und wäre nach dem
// nächsten Update falsch.

// Größe so ausschreiben, wie ein Mensch sie liest: 7,2 MB · 95,4 MB · 24,6 GB.
QString groessenAngabe(qint64 byte)
{
    const auto deutsch = [](double wert, int stellen) {
        return QString::number(wert, 'f', stellen).replace(QLatin1Char('.'), QLatin1Char(','));
    };
    if (byte >= 1073741824)
        return deutsch(byte / 1073741824.0, 1) + QStringLiteral(" GB");
    if (byte >= 1048576)
        return deutsch(byte / 1048576.0, 1) + QStringLiteral(" MB");
    if (byte >= 1024)
        return deutsch(byte / 1024.0, 1) + QStringLiteral(" kB");
    return QString::number(byte) + QStringLiteral(" B");
}

// Verstrichene Zeit in eine Restzeit-Form bringen: 45 Sekunden · 1:05 · 2 Stunden.
QString zeitAngabe(qint64 millisekunden)
{
    if (millisekunden < 0)
        millisekunden = 0;
    const qint64 minuten = millisekunden / 60000;
    const qint64 sekunden = (millisekunden % 60000) / 1000;
    if (minuten >= 60)
        return QStringLiteral("%1 Stunden").arg(minuten / 60);
    if (minuten > 0)
        return QStringLiteral("%1:%2").arg(minuten).arg(sekunden, 2, 10, QLatin1Char('0'));
    return QStringLiteral("%1 Sekunden").arg(sekunden);
}

// Was das Fenster der Einrichtungsroutine mitgibt. Leere Werte bedeutet: die Routine
// fragt im Terminal nach.
struct Antworten {
    QString engine;             // "strata" | "llama" | "ollama" | "lmstudio"
    bool bild = false;
    QString ordnerModus;        // "standard" | "eigen"
    QString ordner;             // leer bei "standard"
    QString fluxFassung;        // "flux3" | "flux2"
    QString serverAdresse;      // die Adresse eines Servers, der schon geantwortet hat
    QString modellVorschlag;    // ein Modellordner, den die Konfiguration nannte
    QString sdCliPfad;          // ein sd-cli, das auf diesem Rechner schon gebaut ist
    QString bildOrdner;         // der Ordner, in dem die FLUX-Modelle schon liegen
};

// Die Antworten in die Datei der Routine schreiben: eine Zeile je Schlüssel. Bewusst
// nicht QStandardPaths — Routine und Shell kennen nur diesen einen Pfad. Leere Rückgabe,
// wenn Verzeichnis oder Datei nicht angelegt werden können.
QString antwortenSchreiben(const Antworten &antworten)
{
    const QString pfad =
        QDir::homePath() + QStringLiteral("/.local/share/horsti/einrichtung-antworten.txt");
    if (!QDir().mkpath(QFileInfo(pfad).absolutePath()))
        return QString();

    QFile datei(pfad);
    if (!datei.open(QIODevice::WriteOnly | QIODevice::Truncate))
        return QString();

    QTextStream strom(&datei);
    strom << "engine=" << antworten.engine << '\n'
          << "bild_erzeugung=" << (antworten.bild ? QStringLiteral("ja") : QStringLiteral("nein")) << '\n'
          << "ordner_modus=" << antworten.ordnerModus << '\n'
          << "ordner=" << (antworten.ordnerModus == QLatin1String("eigen") ? antworten.ordner : QString()) << '\n'
          << "flux_fassung=" << antworten.fluxFassung << '\n';
    // Was die Suche ergeben hat, geht mit: die Adresse eines Servers, der schon antwortet,
    // und der Modellordner, den eine Konfiguration nannte. Die Routine fragt danach nach.
    if (!antworten.serverAdresse.isEmpty())
        strom << "server_adresse=" << antworten.serverAdresse << '\n';
    if (!antworten.modellVorschlag.isEmpty())
        strom << "modell_ordner_vorschlag=" << antworten.modellVorschlag << '\n';
    // Dasselbe für die Bild-Erzeugung: ein sd-cli, das schon gebaut ist, und der Ordner,
    // in dem die FLUX-Modelle schon liegen. Die Routine benutzt beides, statt zu bauen.
    if (!antworten.sdCliPfad.isEmpty())
        strom << "sd_cli_pfad=" << antworten.sdCliPfad << '\n';
    if (!antworten.bildOrdner.isEmpty())
        strom << "bild_ordner=" << antworten.bildOrdner << '\n';
    strom.flush();
    if (strom.status() != QTextStream::Ok) {
        datei.close();
        return QString();
    }
    datei.close();
    return pfad;
}

// /var/tmp statt /tmp: das Paket ist ~170 MB und /tmp liegt als tmpfs im Arbeitsspeicher.
QString extractPackage(const QString &exePath, const Payload &payload, QString *error)
{
    QFile self(exePath);
    if (!self.open(QIODevice::ReadOnly)) {
        *error = QStringLiteral("Die Installationsdatei konnte nicht gelesen werden.");
        return QString();
    }
    self.seek(payload.offset);

    // apt nimmt ein .deb nur, wenn der Name auch auf .deb endet — die Endung ist Pflicht.
    const QString target = QStringLiteral("/var/tmp/horst-%1-installer.deb").arg(payload.version);
    QFile out(target);
    if (!out.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
        *error = QStringLiteral("Es konnte keine Arbeitsdatei in /var/tmp angelegt werden. "
                                "Ist die Festplatte voll?");
        return QString();
    }

    qint64 remaining = static_cast<qint64>(payload.size);
    QByteArray buffer;
    while (remaining > 0) {
        buffer = self.read(qMin<qint64>(remaining, 4 * 1024 * 1024));
        if (buffer.isEmpty()) {
            *error = QStringLiteral("Die Installationsdatei ist unvollständig.");
            out.remove();
            return QString();
        }
        if (out.write(buffer) != buffer.size()) {
            *error = QStringLiteral("Die Arbeitsdatei konnte nicht geschrieben werden. "
                                    "Ist die Festplatte voll?");
            out.remove();
            return QString();
        }
        remaining -= buffer.size();
    }
    out.close();
    return target;
}

} // namespace

class InstallerWindow : public QWidget
{
    Q_OBJECT

public:
    InstallerWindow()
    {
        exePath_ = QFileInfo(QStringLiteral("/proc/self/exe")).canonicalFilePath();
        payload_ = readPayloadInfo(exePath_);
        // Die Einrichtung läuft als Kindprozess dieses Fensters: ihr Fortschritt und ihre
        // Fragen stehen in einer Datei, die hier jede Sekunde nachgelesen wird, und ihre
        // Antworten nimmt sie aus der Antwortdatei. Die Herzdatei sagt der Routine bei
        // jedem Nachlesen, dass dieses Fenster noch hinschaut — ohne sie fragt sie im
        // Terminalfenster, in dem sie ihre Ausgabe schreibt.
        fortschrittsDatei_ = QDir::homePath() + QStringLiteral("/.local/share/horsti/einrichtung-fortschritt.txt");
        frageAntwortDatei_ = QDir::homePath() + QStringLiteral("/.local/share/horsti/einrichtung-frage-antwort.txt");
        fensterHerzDatei_ = QDir::homePath() + QStringLiteral("/.local/share/horsti/einrichtung-fenster.txt");

        // Ist Horst hier schon installiert? Das wird vor dem ersten Klick gebraucht: ohne
        // diese Antwort gibt es keinen Grund, überhaupt nach einem Update-Weg zu fragen.
        horstPaket_ = horstNachschau(payload_.version);

        // Vorläufig bis zur Klickbox-Seite: die Nachschau steht in der Titelleiste.
        fund_ = nachsehen();
        setWindowTitle(QStringLiteral("Horst installieren — %1").arg(fund_.fundText));
        setMinimumWidth(520);
        buildUi();

        if (!payload_.valid) {
            showFailure(payload_.error, QString());
            installButton_->setEnabled(false);
        }
    }

protected:
    void closeEvent(QCloseEvent *event) override
    {
        // Während das Paket eingespielt wird, darf das Fenster nicht weg — ein halb installiertes
        // System wäre für den Anfänger nicht mehr zu reparieren. Dasselbe gilt für die
        // Einrichtung: ihr Fortschritt steht in diesem Fenster, und ihr Ende wird hier
        // abgewartet. Dasselbe gilt für die Suche: sie hält gerade die Funde dieses
        // Rechners zusammen, und ohne sie stehen die Klickboxen ins Leere.
        if ((process_ && process_->state() != QProcess::NotRunning) || einrichtungLaeuft_ || sucheLaeuft_
            || auslieferungLaeuft_) {
            event->ignore();
            return;
        }
        event->accept();
    }

private slots:
    void startInstall()
    {
        // Erst die Antworten, dann die Arbeit: die Routine im Terminal liest die Datei,
        // und ohne sie wüsste sie nicht, was sie einrichten soll. Lässt sich die Datei
        // nicht schreiben, bleibt das Einspielen aus — es wird nichts installiert, was niemand
        // eingerichtet haben will.
        stacked_->setCurrentIndex(0);
        const QString antwortPfad = antwortenSchreiben(antwortenSammeln());
        if (antwortPfad.isEmpty()) {
            showFailure(QStringLiteral(
                            "Deine Antworten konnten nicht gespeichert werden. Der Ordner "
                            "%1 ließ sich nicht anlegen oder schreiben.")
                            .arg(QDir::homePath() + QStringLiteral("/.local/share/horsti")),
                        QString());
            allowRetry();
            return;
        }
        nurUpdate_ = false;
        paketEinspielen();
    }

    // Der Update-Weg: dasselbe Paket, dieselbe Passwortabfrage — nur die Antworten der
    // Klickbox-Seite werden nicht geschrieben und die Einrichtungsroutine bleibt aus. Es
    // wird nichts gefragt, weil nichts eingerichtet wird: Horst ist hier schon eingerichtet.
    void startUpdate()
    {
        stacked_->setCurrentIndex(0);
        nurUpdate_ = true;
        paketEinspielen();
    }

    // Root-Rechte für den ganzen Installer, so wie sudo sie vorsieht: erst nachsehen, ob der
    // Zeitstempel dieses Terminals noch gilt — die Vorab-Stufe fragt das Passwort schon, bevor
    // es dieses Fenster gibt. Sonst wird hier danach gefragt. Das Passwort geht über die
    // Leitung an sudo -S und wird nicht behalten; danach reicht der Zeitstempel für alles.
    bool sudoZeitstempelHolen()
    {
        if (sudoGeholt_)
            return true;

        QProcess pruefung;
        pruefung.start(QStringLiteral("sudo"), {QStringLiteral("-n"), QStringLiteral("-v")});
        pruefung.waitForFinished(8000);
        if (pruefung.exitStatus() == QProcess::NormalExit && pruefung.exitCode() == 0) {
            sudoGeholt_ = true;
            return true;
        }

        bool angenommen = false;
        const QString passwort = QInputDialog::getText(
            this, QStringLiteral("Passwort für die Installation"),
            QStringLiteral("Horst wird über die Paketverwaltung installiert. Dafür wird dein "
                           "Passwort gebraucht:"),
            QLineEdit::Password, QString(), &angenommen);
        if (!angenommen || passwort.isEmpty())
            return false;

        QProcess freischalten;
        freischalten.start(QStringLiteral("sudo"), {QStringLiteral("-S"), QStringLiteral("-v")});
        freischalten.write(passwort.toUtf8() + '\n');
        freischalten.waitForBytesWritten(5000);
        freischalten.closeWriteChannel();
        freischalten.waitForFinished(15000);
        sudoGeholt_ = freischalten.exitStatus() == QProcess::NormalExit
                      && freischalten.exitCode() == 0;
        return sudoGeholt_;
    }

    // Beide Wege laufen über dasselbe Einspielen des Pakets. Getrennt ist nur, was danach
    // kommt: die Einrichtung im Terminal, oder das Erneuern der ausgelieferten Dateien.
    void paketEinspielen()
    {
        QString error;
        packagePath_ = extractPackage(exePath_, payload_, &error);
        if (packagePath_.isEmpty()) {
            showFailure(error, QString());
            return;
        }

        if (!sudoZeitstempelHolen()) {
            showFailure(QStringLiteral("Ohne Passwort wird Horst nicht installiert — die "
                                       "Installation ist nicht angefangen."),
                        QString());
            allowRetry();
            return;
        }

        installButton_->setEnabled(false);
        cancelButton_->setEnabled(false);
        // Die Wegwahl ist entschieden — während das Paket läuft, darf sie sich nicht mehr ändern.
        if (wegKasten_) {
            updateRadio_->setEnabled(false);
            neuRadio_->setEnabled(false);
        }
        progress_->setVisible(true);
        progress_->setRange(0, 0); // unbestimmt, bis das Paket seinen ersten Schritt meldet
        aptGesamt_ = 0;
        aptErledigt_ = 0;
        status_->setVisible(true);
        status_->setText(QStringLiteral("Horst wird über die Paketverwaltung installiert …"));

        process_ = new QProcess(this);
        process_->setProcessChannelMode(QProcess::MergedChannels);
        connect(process_, &QProcess::readyReadStandardOutput, this, &InstallerWindow::readOutput);
        connect(process_, &QProcess::finished, this, &InstallerWindow::installFinished);

        // apt-get spielt das .deb ein und löst dabei die Abhängigkeiten aus den Quellen auf.
        // DEBIAN_FRONTEND=noninteractive, weil das Fenster keine Rückfragen von dpkg
        // beantworten kann: ohne diese Angabe hängt dpkg in einer Frage, die niemand sieht.
        // (sudo kürzt die Umgebung ohnehin zusammen, darum steht die Variable hinter env.)
        //
        // --allow-downgrades: beim Erneuern kann die Paketzahl niedriger sein als die schon
        // installierte — ohne diese Angabe bricht apt ab und der Nutzer sieht ein
        // Installationsfenster, das nichts installiert.
        //
        // --reinstall: ohne diese Angabe sagt apt bei derselben Zahl nur "already the newest
        // version" und lässt die Dateien liegen. Genau das erwartet der Erneuern-Weg.
        //
        // Dpkg::Options::=--force-overwrite: Hat der Nutzer Horst vorher an dpkg vorbei
        // installiert (z.B. von Hand), liegen die Dateien herrenlos im System und dpkg bricht
        // mit "trying to overwrite" ab. Begrenzt wird dadurch nichts — dpkg überschreibt nur
        // die Dateien, die sein eigenes Paket betreffen.
        //
        // sudo -n: das Passwort ist schon geholt (sudo -v), diese Zeile fragt nicht noch
        // einmal. -n statt -S, weil das Passwort nie durch eine Leitung oder ein Fenster geht.
        process_->start(QStringLiteral("sudo"),
                        {QStringLiteral("-n"), QStringLiteral("env"),
                         QStringLiteral("DEBIAN_FRONTEND=noninteractive"),
                         QStringLiteral("apt-get"), QStringLiteral("install"),
                         QStringLiteral("-y"), QStringLiteral("--allow-downgrades"),
                         QStringLiteral("--reinstall"),
                         QStringLiteral("-o"),
                         QStringLiteral("Dpkg::Options::=--force-overwrite"),
                         packagePath_});
    }

    void readOutput()
    {
        QProcess *quelle = qobject_cast<QProcess *>(sender());
        if (!quelle)
            return;
        const QString chunk = QString::fromUtf8(quelle->readAllStandardOutput());
        log_ += chunk;
        // Die Routine läuft in einem Terminalfenster; was sie dem Startprozess mitteilt,
        // ist die Nachlese davon in den technischen Details.
        if (quelle == routine_ && !chunk.isEmpty()) {
            // Was der Startprozess über seinen eigenen Misserfolg sagt, ist die Meldung,
            // die am Ende im Fenster steht — das Fenster rät sie nicht.
            startMeldung_ += chunk;
            details_->append(chunk.trimmed());
        }
        // Dasselbe gilt für die Auslieferung: welche Datei erneuert wurde und welche nicht,
        // sagt Horst selbst — das Fenster erfindet keine Dateiliste.
        if (quelle == auslieferung_ && !chunk.isEmpty()) {
            auslieferungMeldung_ += chunk;
            details_->append(chunk.trimmed());
        }

        // apt-get und dpkg melden ihren Fortschritt so: vorweg die Zahl der Pakete
        // („1 newly installed"), danach spielt dpkg eins nach dem anderen ein und sagt je
        // Paket „Setting up horsti (0.1.262) …". Aus beidem wird der Balken.
        static const QRegularExpression aptAnzahl(QStringLiteral("(\\d+) newly installed"));
        static const QRegularExpression aptSchritt(QStringLiteral("Setting up (\\S+)"));
        const auto anzahl = aptAnzahl.match(chunk);
        if (anzahl.hasMatch())
            aptGesamt_ = anzahl.captured(1).toInt();
        auto schritte = aptSchritt.globalMatch(chunk);
        while (schritte.hasNext()) {
            const auto schritt = schritte.next();
            ++aptErledigt_;
            if (aptGesamt_ > 0) {
                progress_->setRange(0, aptGesamt_);
                progress_->setValue(aptErledigt_);
            }
            status_->setText(QStringLiteral("Installiere %1 …").arg(schritt.captured(1)));
        }

        fortschrittLesen(chunk);
    }

    // Das Fortschrittsprotokoll der Einrichtungsroutine: „Fortschritt: <zweig> <bereits>/<gesamt>".
    // Ein Zweig ist fertig, wenn bereits und gesamt gleich sind; die letzte Zeile
    // „Fortschritt: fertig" sagt der Routine-Ende — danach ist die Einrichtung durch.
    void fortschrittLesen(const QString &text)
    {
        static const QRegularExpression zeile(
            QStringLiteral("Fortschritt: (\\S+) (\\d+)/(\\d+)"));
        auto matches = zeile.globalMatch(text);
        while (matches.hasNext()) {
            const auto match = matches.next();
            const QString zweig = match.captured(1);
            const qint64 bereits = match.captured(2).toLongLong();
            const qint64 gesamt = match.captured(3).toLongLong();
            if (zweig == QLatin1String("fertig")) {
                einrichtungFertig();
                return;
            }
            zeigeFortschritt(zweig, bereits, gesamt);
        }
    }

    void installFinished(int exitCode, QProcess::ExitStatus exitStatus)
    {
        QFile::remove(packagePath_);
        progress_->setVisible(false);
        status_->setVisible(false);

        if (exitStatus == QProcess::NormalExit && exitCode == 0) {
            if (nurUpdate_)
                startAuslieferung();
            else
                startEinrichtung();
            return;
        }

        // sudo hat nicht durchgedurft: kein Zeitstempel mehr, kein Terminal zum Fragen, oder
        // das Passwort war falsch. Gesehen werden die Sätze, die sudo selbst sagt — nicht ein
        // bloßes „sudo" im Text von apt: apt empfiehlt gern „sudo apt-get …", und das ist kein
        // Passwortproblem. Dann wird beim nächsten Versuch neu gefragt.
        if (log_.contains(QStringLiteral("a password is required"))
            || log_.contains(QStringLiteral("terminal is required"))
            || log_.contains(QStringLiteral("incorrect password attempts"))
            || log_.contains(QStringLiteral("no tty present"))) {
            sudoGeholt_ = false;
            showFailure(QStringLiteral(
                            "Für die Installation braucht dieses Programm dein Passwort. "
                            "Bitte erneut versuchen — die Abfrage kommt dann im Fenster."),
                        log_);
            allowRetry();
            return;
        }

        if (log_.contains(QStringLiteral("trying to overwrite"))) {
            showFailure(QStringLiteral(
                            "Auf diesem System liegen noch Reste einer früheren "
                            "Horst-Installation, die nicht über die Paketverwaltung "
                            "eingerichtet wurde. Sie müssen einmalig entfernt werden — "
                            "die betroffenen Dateien stehen unter \"Technische Details\"."),
                        log_);
            allowRetry();
            return;
        }

        if (log_.contains(QStringLiteral("unmet dependencies"))
            || log_.contains(QStringLiteral("not installable"))
            || log_.contains(QStringLiteral("Unable to locate package"))) {
            showFailure(QStringLiteral(
                            "Ein benötigtes Programm wird auf diesem System nicht gefunden. "
                            "Das passiert, wenn die Paketliste veraltet ist. Bitte einmal "
                            "aktualisieren (sudo apt update) und den Installer danach erneut "
                            "starten."),
                        log_);
            allowRetry();
            return;
        }

        showFailure(QStringLiteral("Die Installation ist fehlgeschlagen."), log_);
        allowRetry();
    }

    // Der Update-Weg nach dem Paket: die Dateien, die Horst ausliefert — die Vorlage, der
    // FLUX-Umschalter und die Anleitungen — kommen auf den Stand dieses Programms. Das läuft
    // in diesem Fenster und nicht im Terminal, weil hier nichts gefragt wird: es werden nur
    // Dateien erneuert, und jede vorher gesichert. Horst meldet pro Datei einen Satz, und
    // was es meldet, steht in den technischen Details.
    void startAuslieferung()
    {
        progress_->setVisible(true);
        progress_->setRange(0, 0);
        status_->setVisible(true);
        status_->setText(QStringLiteral("Erneuere die Dateien, die Horst ausliefert …"));
        detailsToggle_->setVisible(true);
        cancelButton_->setEnabled(false);

        auslieferungLaeuft_ = true;
        auslieferungMeldung_.clear();

        auslieferung_ = new QProcess(this);
        auslieferung_->setProcessChannelMode(QProcess::MergedChannels);
        connect(auslieferung_, &QProcess::readyReadStandardOutput, this, &InstallerWindow::readOutput);
        connect(auslieferung_, &QProcess::finished, this, &InstallerWindow::auslieferungFertig);
        auslieferung_->start(QStringLiteral("/opt/Horst/resources/horst"),
                             {QStringLiteral("--auslieferung")});
    }

    void auslieferungFertig(int exitCode, QProcess::ExitStatus exitStatus)
    {
        auslieferungLaeuft_ = false;
        progress_->setVisible(false);
        status_->setVisible(false);

        if (exitStatus != QProcess::NormalExit || exitCode != 0) {
            // Das Paket ist schon drauf — nur die ausgelieferten Dateien blieben alt. Der
            // Nutzer kann es im Terminal nachholen, statt alles noch einmal zu installieren.
            showFailure(QStringLiteral(
                            "Horst ist aktualisiert, aber die Dateien, die Horst ausliefert, "
                            "konnten nicht erneuert werden.\n\nIm Terminal nachholen: "
                            "/opt/Horst/resources/horst --auslieferung"),
                        log_.isEmpty() ? auslieferungMeldung_ : log_);
            allowRetry();
            return;
        }
        showSuccess();
    }

    // Die Einrichtungsroutine: sie läuft sichtbar in einem Terminalfenster, weil ihr
    // Strata-Teil ein echtes Terminal braucht. Dieses Fenster bleibt deshalb die
    // Fortschrittsanzeige, und der Startprozess meldet nur, ob ein Terminal gefunden wurde.
    void startEinrichtung()
    {
        progress_->setVisible(true);
        progress_->setRange(0, 0);
        status_->setVisible(true);
        status_->setText(QStringLiteral("Richte Horst ein — das Terminalfenster öffnet sich …"));
        detailsToggle_->setVisible(true);
        cancelButton_->setEnabled(true);
        cancelButton_->setText(QStringLiteral("Nicht mehr warten"));

        einrichtungLaeuft_ = true;
        fortschrittsPosition_ = 0;
        startMeldung_.clear();
        QFile::remove(fortschrittsDatei_);
        QFile::remove(frageAntwortDatei_);
        frageId_ = 0;

        routine_ = new QProcess(this);
        routine_->setProcessChannelMode(QProcess::MergedChannels);
        connect(routine_, &QProcess::readyReadStandardOutput, this, &InstallerWindow::readOutput);
        connect(routine_, &QProcess::finished, this, &InstallerWindow::einrichtungStartFertig);
        routine_->start(QStringLiteral("/opt/Horst/resources/horst"),
                        {QStringLiteral("--einrichtung")});

        fortschrittsTimer_ = new QTimer(this);
        connect(fortschrittsTimer_, &QTimer::timeout, this, &InstallerWindow::fortschrittNachlesen);
        fortschrittsTimer_->start(1000);
    }

    // Die Fortschrittssätze stehen in der Datei der Routine — ihre Ausgabe geht ins
    // Terminal, nicht in dieses Fenster. Gelesen wird ab der letzten bekannten Stelle.
    void fortschrittNachlesen()
    {
        // Die Herzdatei sagt der Routine bei jedem Nachlesen: dieses Fenster schaut gerade
        // hin. Solange sie frisch ist, bleibt eine Frage dieser Oberfläche überlassen;
        // hört dieses Fenster auf zu lesen, veraltet sie und die Routine fragt im Terminal.
        einrichtungsOrdnerAnlegen();
        QFile herz(fensterHerzDatei_);
        if (herz.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
            herz.write(QByteArray::number(QDateTime::currentSecsSinceEpoch()));
            herz.close();
        }

        QFile datei(fortschrittsDatei_);
        if (!datei.exists() || !datei.open(QIODevice::ReadOnly))
            return;
        datei.seek(fortschrittsPosition_);
        const QString neuerText = QString::fromUtf8(datei.readAll());
        fortschrittsPosition_ = datei.size();
        datei.close();
        if (!neuerText.isEmpty())
            details_->append(neuerText.trimmed());
        fortschrittLesen(neuerText);
        frageLesen(neuerText);
    }

    // Die Fragebehandlung ist gewöhnlicher Code, keine Signalannahme: sie wird von den
    // Knöpfen und dem Freifeld angesprochen. Der Frageblock muss vor ihr stehen, weil ihre
    // Signaturen ihn nennen.
private:
    // Ein Frageblock, so wie die Routine ihn schreibt (siehe horsti_einrichtung.sh):
    //     Frage: <id> / Frage-Text: <die Frage> / Frage-Option: <wert> | <Knopf> …
    //     Frage-Freitext: ja, wenn eine freie Eingabe erlaubt ist.
    // Ein Block wird von der Routine mit EINEM printf geschrieben, kommt also ganz in
    // einem Nachlesen an — eine halbe Frage steht hier nie.
    struct FrageBlock
    {
        int id = 0;
        QString text;
        QVector<QPair<QString, QString>> optionen;   // Antwortwert, Knopftext
        bool freitext = false;
    };

    // Der Ordner, in dem die Routine und dieses Fenster ihre Dateien austauschen. Er kann
    // noch fehlen, wenn die Routine noch nichts geschrieben hat — vor dem eigenen Schreiben
    // wird er angelegt.
    static void einrichtungsOrdnerAnlegen()
    {
        QDir ordner(QDir::homePath() + QStringLiteral("/.local/share/horsti"));
        if (!ordner.exists())
            ordner.mkpath(QStringLiteral("."));
    }

    void frageLesen(const QString &neuerText)
    {
        FrageBlock blok;
        const QStringList zeilen = neuerText.split(QLatin1Char('\n'));
        for (const QString &zeile : zeilen) {
            if (zeile.startsWith(QStringLiteral("Frage: "))) {
                frageAnzeigen(blok);
                blok = FrageBlock();
                blok.id = zeile.mid(7).trimmed().toInt();
            } else if (zeile.startsWith(QStringLiteral("Frage-Text: "))) {
                blok.text = zeile.mid(12);
            } else if (zeile.startsWith(QStringLiteral("Frage-Option: "))) {
                const QString rest = zeile.mid(14);
                const int trenner = rest.indexOf(QStringLiteral(" | "));
                if (trenner < 0)
                    blok.optionen.append(qMakePair(rest.trimmed(), rest.trimmed()));
                else
                    blok.optionen.append(qMakePair(rest.left(trenner).trimmed(),
                                                   rest.mid(trenner + 3).trimmed()));
            } else if (zeile.startsWith(QStringLiteral("Frage-Freitext"))) {
                blok.freitext = true;
            }
        }
        frageAnzeigen(blok);
    }

    // Ein Frageblock, der beantwortet werden soll. Beantwortet wird nur die neueste
    // Frage — eine ältere, die schon beantwortet wurde, erscheint hier kein zweites Mal.
    void frageAnzeigen(const FrageBlock &blok)
    {
        if (blok.id <= frageId_ || blok.text.isEmpty())
            return;
        frageId_ = blok.id;
        frageText_->setText(blok.text);
        while (QLayoutItem *alt = frageOptionLayout_->takeAt(0)) {
            if (alt->widget())
                alt->widget()->deleteLater();
            delete alt;
        }
        for (const auto &option : blok.optionen) {
            const QString wert = option.first;
            const QString beschriftung = option.second.isEmpty() ? wert : option.second;
            auto *knopf = new QPushButton(beschriftung);
            const int id = blok.id;
            connect(knopf, &QPushButton::clicked, this, [this, id, wert] { frageSenden(id, wert); });
            frageOptionLayout_->addWidget(knopf);
        }
        frageFreifeld_->setVisible(blok.freitext);
        frageFreifeld_->clear();
        frageKasten_->setVisible(true);
        status_->setVisible(true);
        status_->setText(QStringLiteral("Die Einrichtung fragt — die Antwort geht an dieses Fenster."));
    }

    // Die Antwort in die Antwortdatei der Routine: zwei Zeilen „frage=" und „antwort=".
    // Die Routine nimmt sie, solange ihre Herzdatei frisch ist; danach fragt sie im
    // Terminal, damit nichts hängt.
    void frageSenden(int id, const QString &wert)
    {
        if (wert.isEmpty())
            return;
        einrichtungsOrdnerAnlegen();
        // Erst die Behelfsdatei, dann umbenannt: die Routine sieht die Antwortdatei nur
        // ganz oder gar nicht, nie eine halbe Zeile.
        const QString behelff = frageAntwortDatei_ + QStringLiteral(".behelf");
        QFile datei(behelff);
        if (!datei.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
            status_->setText(QStringLiteral("Die Antwort konnte nicht geschrieben werden — "
                                            "bitte im Terminalfenster antworten."));
            return;
        }
        QTextStream strom(&datei);
        strom << "frage=" << id << '\n' << "antwort=" << wert << '\n';
        strom.flush();
        datei.close();
        QFile::remove(frageAntwortDatei_);
        if (!datei.rename(frageAntwortDatei_)) {
            status_->setText(QStringLiteral("Die Antwort konnte nicht fertiggestellt werden — "
                                            "bitte im Terminalfenster antworten."));
            return;
        }
        frageKasten_->setVisible(false);
        details_->append(QStringLiteral("Antwort gesendet: %1").arg(wert));
        status_->setText(QStringLiteral("Antwort gesendet — die Einrichtung arbeitet weiter."));
    }

    // Die freie Eingabe einer Frage, die eine Antwort als Text erlaubt (Ordner, Modellname).
    void frageFreitextSenden() { frageSenden(frageId_, frageFreifeld_->text().trimmed()); }

private slots:

    // Der Startprozess ist durch, die Routine läuft weiter im Terminal. Ein anderer
    // Ausgang als 0 heißt: auf diesem System ist kein Terminalprogramm zu finden.
    void einrichtungStartFertig(int exitCode, QProcess::ExitStatus exitStatus)
    {
        if (exitStatus == QProcess::NormalExit && exitCode == 0) {
            status_->setText(QStringLiteral("Die Einrichtung läuft in deinem Terminalfenster."));
            return;
        }
        einrichtungAufhoerenZuWarten();
        // Der Startprozess kennt den Grund, das Fenster kennt nur den häufigsten.
        QString text = startMeldung_.trimmed();
        if (text.isEmpty())
            text = QStringLiteral(
                "Horst ist installiert, aber die Einrichtung konnte nicht starten: "
                "auf diesem System ist kein Terminalprogramm zu finden.");
        text += QStringLiteral("\n\nIm Terminal von Hand nachholen: bash %1/.local/share/horsti/horsti_einrichtung.sh")
                    .arg(QDir::homePath());
        showFailure(text, log_);
    }

    // Der Knopf links ist während des Pakets nur „zu", während der Einrichtung ist er der
    // Ausweg: dieses Fenster kann das Ende der Routine nicht sehen (die läuft in einem
    // eigenen Terminal), also darf es den Nutzer nicht dauerhaft festhalten.
    void knopfAbbrechen()
    {
        if (process_ && process_->state() != QProcess::NotRunning)
            return; // das Paket läuft — hier wird nichts abgebrochen
        if (einrichtungLaeuft_) {
            einrichtungAufhoerenZuWarten();
            message_->setText(QStringLiteral(
                "Die Einrichtung läuft weiter in deinem Terminalfenster.\n\n"
                "Dieses Fenster kann jetzt geschlossen werden."));
            cancelButton_->setText(QStringLiteral("Schließen"));
            return;
        }
        close();
    }

    void einrichtungAufhoerenZuWarten()
    {
        einrichtungLaeuft_ = false;
        if (fortschrittsTimer_)
            fortschrittsTimer_->stop();
        progress_->setVisible(false);
        status_->setVisible(false);
        // Kein Lebenszeichen mehr: die Routine merkt an der Herzdatei, dass hier niemand
        // mehr antwortet, und fragt ihrerseits im Terminal.
        frageKasten_->setVisible(false);
    }

    // Die Routine hat ihr Ende gemeldet.
    void einrichtungFertig()
    {
        einrichtungAufhoerenZuWarten();
        showSuccess();
    }

    void toggleDetails(bool visible) { details_->setVisible(visible); }

    // Der Knopf unten rechts tut seitlich, was die Seite von ihm verlangt: auf Seite 0
    // öffnet er die Klickboxen, auf Seite 1 nimmt sie an und beginnt die Installation.
    // Die Einrichtung danach läuft in der Routine im Terminal.
    void hauptKnopf()
    {
        // Während die Suche läuft, ist der Knopf außer Kraft: die Suche verarbeitet dabei
        // Ereignisse, und ein zweiter Klick würde eine zweite Suche ins selbe Fenster legen.
        // Dasselbe gilt für die Auslieferung — sie erneuert gerade Dateien.
        if (sucheLaeuft_ || auslieferungLaeuft_)
            return;
        if (stacked_->currentIndex() == 0) {
            // Ist Horst schon installiert, entscheidet die Klickbox, welcher Weg geht. Ohne
            // Installation gibt es diese Wahl nicht, und es bleibt der bekannte Weg.
            if (updateRadio_ && updateRadio_->isChecked()) {
                startUpdate();
                return;
            }
            zeigeEinrichtung();
            return;
        }
        startInstall();
    }

    // Die Wegwahl ist erst da, wenn sie getroffen ist: ohne Auswahl bleibt der Knopf zu.
    void wegGeaendert()
    {
        // Ohne gültige Paketdatei bleibt der Knopf zu, egal welche Wegwahl getroffen wird.
        if (!horstPaket_.installiert || !payload_.valid || sucheLaeuft_ || auslieferungLaeuft_)
            return;
        installButton_->setEnabled(wegGruppe_->checkedButton() != nullptr);
        installButton_->setText(updateRadio_->isChecked() ? QStringLiteral("Aktualisieren")
                                                          : QStringLiteral("Installieren"));
    }

    void zeigeEinrichtung()
    {
        // Die Suche fällt jetzt: der Nutzer hat gerade „Installieren" geklickt, und was auf
        // diesem Rechner ist, soll auf der Klickbox-Seite stehen. Der Home-Durchgang kann
        // dauern — die Meldung steht vorher da, und das Fenster malt sie vorher aus.
        status_->setVisible(true);
        status_->setText(QStringLiteral("Ich schaue auf diesem Rechner nach Engine, Bild-Erzeugung und "
                                        "Modellordner — das kann einen Augenblick dauern, weil nach schon "
                                        "vorhandener Software gesucht wird …"));
        // Der Balken läuft ohne Zähler mit: eine Suche hat keine Bytes, die man abzählen
        // könnte, aber ein stehendes Fenster sieht für den Nutzer aus wie ein hängt.
        progress_->setVisible(true);
        progress_->setRange(0, 0);
        QApplication::processEvents();
        QString nichtZugeordnet;
        HomeVorrat vorrat;                       // der Home-Durchgang wird nur einmal gegangen
        vorrat.meldung = [this](const QString &wurzel) {
            // Die große Suche fängt gerade an: der Nutzer soll sehen, was jetzt passiert
            // und dass es kurz dauert, statt ein stehendes Fenster zu haben.
            status_->setVisible(true);
            status_->setText(QStringLiteral("Ich suche in %1 nach schon vorhandener Software — "
                                            "das kann ein paar Sekunden dauern …").arg(wurzel));
            QApplication::processEvents();
        };
        sucheLaeuft_ = true;
        installButton_->setEnabled(false);
        cancelButton_->setEnabled(false);
        QElapsedTimer suchZeit;
        suchZeit.start();
        engineFunde_ = enginesuchen(&nichtZugeordnet, &vorrat);
        fluxFund_ = fluxsuchen(&vorrat, engineFunde_);
        suchDauer_ = suchZeit.elapsed();
        sucheLaeuft_ = false;
        cancelButton_->setEnabled(true);
        bildGesucht_ = true;
        progress_->setVisible(false);
        status_->setVisible(false);

        QStringList texte;
        bool etwasGefunden = false;
        for (const EngineFund &fund : engineFunde_) {
            texte << fundTextFuer(fund);
            if (fund.installiert || fund.läuft)
                etwasGefunden = true;
        }
        if (!nichtZugeordnet.isEmpty())
            texte << QStringLiteral("Auf %1 antwortet ein Server, aber als sein Eigentümer ist kein bekanntes Programm zu erkennen.").arg(nichtZugeordnet);
        if (!etwasGefunden)
            texte << QStringLiteral("Auf diesem Rechner wurde keine Engine gefunden — es wird neu eingerichtet.");
        // Die Dauer bleibt auf der Klickbox-Seite stehen: wer den Balken nicht gesehen
        // hat, sieht wenigstens, dass die Suche wirklich gelaufen ist und wie lang sie war.
        texte.prepend(QStringLiteral("Die Suche auf diesem Rechner hat %1 gedauert — gefunden wurde, "
                                    "was unten steht.").arg(zeitAngabe(suchDauer_)));
        fundListe_->setText(texte.join(QStringLiteral("\n")));
        fundListe_->setVisible(true);

        // Ein gefundener fremder Server wird angeboten, aber nie installiert (E14).
        ollamaRadio_->setVisible(fundZu(QStringLiteral("ollama")) != nullptr);
        lmstudioRadio_->setVisible(fundZu(QStringLiteral("lmstudio")) != nullptr);

        // Vorausgewählt wird nur, wenn auf diesem Rechner genau eine Engine in Frage kommt.
        const EngineFund *vorgeschlagen = nullptr;
        int inFrage = 0;
        for (const EngineFund &fund : engineFunde_) {
            if (!fund.installiert && !fund.läuft)
                continue;
            if (fremdeEngine(fund.schlüssel) && !fund.läuft)
                continue;              // ein fremder Server ist nur laufend eine Wahl
            ++inFrage;
            vorgeschlagen = &fund;
        }
        if (inFrage == 1 && vorgeschlagen) {
            QRadioButton *knopf = llamaRadio_;
            if (vorgeschlagen->schlüssel == QLatin1String("strata"))
                knopf = strataRadio_;
            else if (vorgeschlagen->schlüssel == QLatin1String("ollama"))
                knopf = ollamaRadio_;
            else if (vorgeschlagen->schlüssel == QLatin1String("lmstudio"))
                knopf = lmstudioRadio_;
            if (knopf->isVisible())
                knopf->setChecked(true);
        }

        // FLUX.2 wird nur angeboten, wenn seine Bestückung wirklich vollständig hier liegt.
        // Standard bleibt FLUX.3 — auch dann, denn die älteren Modelle bleiben trotzdem liegen.
        flux2Radio_->setVisible(fluxFund_.flux2Da);
        flux2Radio_->setEnabled(bildCheck_->isChecked() && fluxFund_.flux2Da);
        if (bildCheck_->isChecked() && !flux3Radio_->isChecked() && !flux2Radio_->isChecked())
            flux3Radio_->setChecked(true);

        stacked_->setCurrentIndex(1);
        installButton_->setText(QStringLiteral("Weiter"));
        installButton_->setEnabled(engineGruppe_->checkedButton() != nullptr);
        engineStatusAktualisieren();
        modellStatusAktualisieren();
        fluxStatusAktualisieren();
    }

    // Ein Fund wird nur gezählt, wenn die Suche auf diesem Rechner etwas ergeben hat:
    // installiert oder ein Server, der als dieses Programm erkannt antwortet. Ein Knopf
    // für ein Programm, das hier nicht ist, bringt dem Nutzer nichts.
    const EngineFund *fundZu(const QString &schlüssel) const
    {
        for (const EngineFund &fund : engineFunde_) {
            if (fund.schlüssel == schlüssel && (fund.installiert || fund.läuft))
                return &fund;
        }
        return nullptr;
    }

    // Genau eine Engine (E13): ohne gewählte Engine gibt es kein Weiter.
    void auswahlGeaendert()
    {
        if (stacked_->currentIndex() == 1)
            installButton_->setEnabled(engineGruppe_->checkedButton() != nullptr);
        // Die Engine entscheidet auch den Standard-Modellordner — beide Zeilen neu.
        engineStatusAktualisieren();
        modellStatusAktualisieren();
    }

    // Der Balken. Restzeit aus bereits übertragenen Bytes und verstrichener Zeit, nicht
    // aus einer angenommenen Geschwindigkeit.
    void zeigeFortschritt(const QString &zweig, qint64 bereits, qint64 gesamt)
    {
        if (!arbeitsZeit_.isValid())
            arbeitsZeit_.start();

        progress_->setVisible(true);
        if (gesamt > 0) {
            progress_->setRange(0, 1000);
            progress_->setValue(static_cast<int>(bereits * 1000 / gesamt));
        } else {
            progress_->setRange(0, 0);
        }

        QString zeile = zweig;
        if (gesamt > 0 && bereits > 0) {
            const qint64 verstrichen = arbeitsZeit_.elapsed();
            const qint64 rest = verstrichen * (gesamt - bereits) / bereits;
            zeile += QStringLiteral(": %1 von %2 · noch etwa %3")
                         .arg(groessenAngabe(bereits), groessenAngabe(gesamt), zeitAngabe(rest));
        } else if (gesamt > 0) {
            zeile += QStringLiteral(": %1 · noch unbekannt").arg(groessenAngabe(gesamt));
        } else {
            zeile += QStringLiteral(": %1").arg(groessenAngabe(bereits));
        }
        status_->setVisible(true);
        status_->setText(zeile);
    }

    // „eigener Ordner" öffnet sofort den Ordnerdialog; ohne Auswahl gilt wieder der
    // Standardordner. Ein Durchsuchen des Dateisystems findet nicht statt.
    void ordnerModusGewaehlt()
    {
        if (!ordnerEigenRadio_->isChecked()) {
            modellStatusAktualisieren();   // zurück auf den Standardordner der Engine
            return;
        }
        const QString gewaehlt = QFileDialog::getExistingDirectory(
            this, QStringLiteral("Ordner für die Modelle wählen"), QDir::homePath());
        if (gewaehlt.isEmpty()) {
            ordnerStandardRadio_->setChecked(true);
            modellStatusAktualisieren();
            return;
        }
        ordnerWaehl_ = gewaehlt;
        // Der Pfad und sein Inhalt stehen unter der Klickbox, nicht nur der Name.
        modellStatusAktualisieren();
    }

    // Zu der Klickbox „Bildmodelle liegen schon vor — ich zeige den Ordner" der Dialog.
    // Ein Abbruch lässt den bisherigen Ordner stehen: eintippen kann man ihn auch.
    void bildOrdnerDialog()
    {
        const QString anfang = bildOrdnerWaehl_.isEmpty() ? QDir::homePath() : bildOrdnerWaehl_;
        const QString gezeigt = QFileDialog::getExistingDirectory(
            this, QStringLiteral("Ordner mit den Bildmodellen zeigen"), anfang);
        if (gezeigt.isEmpty())
            return;
        bildOrdnerPruefen(gezeigt);
    }

    // Was in einem gezeigten Ordner liegt: der Ordner selbst (bis zwei Ebenen tief, das
    // erfasst seinen FLUX-Ordner), seine FLUX-Unterordner und die FLUX-Ordner eine Ebene
    // höher — dort liegen die Modelle fast immer. Der Vater selbst wird nicht durchgangen:
    // er kann eine ganze Festplatte sein. Aus der Funddatei wird der Ordner genommen, der
    // der Einrichtungsroutine genannt wird; sie hängt den FLUX-Ordner selbst daran an.
    void bildOrdnerPruefen(const QString &ordner)
    {
        // Von Hand eingetippt kann relativ sein oder ".." enthalten. Aufgelöst wird hier,
        // nicht bei der Einrichtungsroutine: die läuft in einem anderen Arbeitsordner und
        // würde einen relativen Pfad an einem anderen Ort suchen.
        bildOrdnerWaehl_ = ordner.trimmed().isEmpty()
                               ? QString() : QDir::cleanPath(QDir(ordner).absolutePath());
        if (bildOrdnerFeld_->text() != bildOrdnerWaehl_)
            bildOrdnerFeld_->setText(bildOrdnerWaehl_);
        bildOrdnerFund_ = FluxFund();
        bildOrdnerGrund_.clear();
        if (bildOrdnerWaehl_.isEmpty() || !QFileInfo(bildOrdnerWaehl_).isDir())
            return;
        QStringList orte;
        const auto aufnahme = [&orte](const QString &o) {
            if (!o.isEmpty() && QFileInfo(o).isDir() && !orte.contains(o))
                orte << o;
        };
        aufnahme(bildOrdnerWaehl_);
        for (const QString &u : fluxOrdnerIm(bildOrdnerWaehl_))
            aufnahme(u);
        const QString vater = QFileInfo(bildOrdnerWaehl_).absolutePath();
        for (const QString &u : fluxOrdnerIm(vater))
            aufnahme(u);
        fluxBauteileIn(&bildOrdnerFund_, orte);
        // Liegt eine Diffusion in einem FLUX-Ordner, wird dessen Vater genannt — sonst der
        // gezeigte Ordner selbst. Beides hängt die Routine an, wohin sie soll.
        bildOrdnerGrund_ = bildOrdnerFund_.diffusionsPfad.isEmpty()
                               ? bildOrdnerWaehl_ : fluxGrundAusDatei(bildOrdnerFund_.diffusionsPfad);
    }

    // Ordnerfeld und Hinweis gehören zur Klickbox „Bild-Erzeugung": ohne sie wird nichts
    // eingeladen, dann ist das Zeigen eines Modellordners sinnlos.
    void bildOrdnerSichtbarkeit()
    {
        const bool bild = bildCheck_->isChecked();
        const bool gezeigt = bildOrdnerBox_->isChecked();
        bildOrdnerBox_->setEnabled(bild);
        bildOrdnerKnopf_->setEnabled(bild && gezeigt);
        bildOrdnerFeld_->setVisible(bild && gezeigt);
        bildOrdnerHinweis_->setVisible(bild && gezeigt);
    }

private:
    // Die Klickbox-Seite: Fund der Nachschau, Engine, Modellordner, Bild-Erzeugung.
    QWidget *einrichtungsSeite()
    {
        auto *seite = new QWidget;
        auto *layout = new QVBoxLayout(seite);
        layout->setContentsMargins(20, 20, 20, 16);
        layout->setSpacing(12);

        // Was die Suche beim Klick auf „Installieren" gefunden hat — steht ganz oben.
        fundListe_ = new QLabel;
        fundListe_->setWordWrap(true);
        fundListe_->setVisible(false);
        layout->addWidget(fundListe_);

        auto *engineKasten = new QGroupBox(QStringLiteral("Welche Engine soll laufen?"));
        auto *engineZeile = new QHBoxLayout;
        llamaRadio_ = new QRadioButton(QStringLiteral("llama.cpp"));
        strataRadio_ = new QRadioButton(QStringLiteral("Strata"));
        // Ein schon gefundener fremder Server wird benutzt, aber nie installiert (E14).
        ollamaRadio_ = new QRadioButton(QStringLiteral("Ollama"));
        lmstudioRadio_ = new QRadioButton(QStringLiteral("LM Studio"));
        ollamaRadio_->setVisible(false);
        lmstudioRadio_->setVisible(false);
        engineGruppe_ = new QButtonGroup(this);
        engineGruppe_->addButton(llamaRadio_);
        engineGruppe_->addButton(strataRadio_);
        engineGruppe_->addButton(ollamaRadio_);
        engineGruppe_->addButton(lmstudioRadio_);
        engineZeile->addWidget(llamaRadio_);
        engineZeile->addWidget(strataRadio_);
        engineZeile->addWidget(ollamaRadio_);
        engineZeile->addWidget(lmstudioRadio_);
        engineZeile->addStretch();
        auto *engineLayout = new QVBoxLayout(engineKasten);
        engineLayout->addLayout(engineZeile);
        engineStatusAnzeige_ = new QLabel;
        engineStatusAnzeige_->setWordWrap(true);
        engineStatusAnzeige_->setVisible(false);
        engineStatusAnzeige_->setStyleSheet(hinweisTextFarbe(this));
        engineLayout->addWidget(engineStatusAnzeige_);
        connect(llamaRadio_, &QRadioButton::toggled, this, &InstallerWindow::auswahlGeaendert);
        connect(strataRadio_, &QRadioButton::toggled, this, &InstallerWindow::auswahlGeaendert);
        connect(ollamaRadio_, &QRadioButton::toggled, this, &InstallerWindow::auswahlGeaendert);
        connect(lmstudioRadio_, &QRadioButton::toggled, this, &InstallerWindow::auswahlGeaendert);
        // Eine Engine wird nicht vorausgewählt, bevor gesucht wurde — die Auswahl fällt
        // in zeigeEinrichtung(), weil vorher nicht bekannt ist, was auf diesem Rechner ist.
        layout->addWidget(engineKasten);

        auto *ordnerKasten = new QGroupBox(QStringLiteral("Wo liegen die Modelle?"));
        auto *ordnerLayout = new QVBoxLayout(ordnerKasten);
        ordnerStandardRadio_ = new QRadioButton(QStringLiteral("Standardordner des Programms"));
        ordnerEigenRadio_ = new QRadioButton(QStringLiteral("eigenen Ordner wählen oder erstellen"));
        ordnerStandardRadio_->setChecked(true);
        ordnerLayout->addWidget(ordnerStandardRadio_);
        ordnerLayout->addWidget(ordnerEigenRadio_);
        // Der Ordner und sein Inhalt werden gezeigt, sobald eine Engine feststeht —
        // nicht erst nach der Ordnerwahl.
        ordnerAnzeige_ = new QLabel;
        ordnerAnzeige_->setWordWrap(true);
        ordnerAnzeige_->setStyleSheet(hinweisTextFarbe(this));
        ordnerLayout->addWidget(ordnerAnzeige_);
        connect(ordnerEigenRadio_, &QRadioButton::toggled, this, &InstallerWindow::ordnerModusGewaehlt);
        layout->addWidget(ordnerKasten);

        auto *bildKasten = new QGroupBox(QStringLiteral("Bild-Erzeugung"));
        auto *bildLayout = new QVBoxLayout(bildKasten);
        // Erst sagen, was das ist und was dafür auf diesen Rechner kommt, dann fragen.
        auto *erklaerung = new QLabel(QStringLiteral(
            "Bild-Erzeugung heißt: aus Text ein Bild machen. Standard ist FLUX.3 Klein — "
            "dafür kommen in den Modellordner: das Bildmodell flux3-image-klein-Q6_K (4,9 GB), "
            "der Textencoder Qwen3-VL 4B Q8_0 (4,3 GB) mit seinem Vision-Stück (0,8 GB) und "
            "die VAE (0,3 GB), zusammen 10,3 GB. Dazu das Programm sd-cli aus "
            "stable-diffusion.cpp: ist es auf diesem Rechner schon gebaut, wird es benutzt; "
            "fehlt es, wird es geholt und hier gebaut. Was schon da ist, wird nicht noch "
            "einmal geholt. Fertige Bilder landen immer in ~/Bilder/KI/flux, nie im "
            "Modellordner. Für die Bild-Erzeugung hält der Umschalter den Text-Server an und "
            "startet ihn danach wieder."));
        erklaerung->setWordWrap(true);
        erklaerung->setStyleSheet(hinweisTextFarbe(this));
        bildLayout->addWidget(erklaerung);
        bildCheck_ = new QCheckBox(QStringLiteral("Bild-Erzeugung mit einrichten"));
        bildLayout->addWidget(bildCheck_);

        // Bildmodelle können auf jeder Festplatte in jedem Ordner liegen, oft eine Ebene
        // über dem Ordner, den eine Engine oder eine frühere Einrichtung nennt. Die Suche
        // kennt nur, was in einer Datei nachzulesen ist — wo nichts steht, zeigt der Nutzer
        // den Ordner selbst.
        auto *bildOrdnerZeile = new QHBoxLayout;
        bildOrdnerBox_ = new QCheckBox(QStringLiteral("Bildmodelle liegen schon vor — ich zeige den Ordner"));
        bildOrdnerKnopf_ = new QPushButton(QStringLiteral("Ordner wählen…"));
        bildOrdnerZeile->addWidget(bildOrdnerBox_);
        bildOrdnerZeile->addWidget(bildOrdnerKnopf_);
        bildOrdnerZeile->addStretch();
        bildLayout->addLayout(bildOrdnerZeile);
        bildOrdnerFeld_ = new QLineEdit;
        bildOrdnerFeld_->setPlaceholderText(QStringLiteral("Ordner mit den Bildmodellen — auch von Hand eintippbar"));
        bildLayout->addWidget(bildOrdnerFeld_);
        auto *bildOrdnerHinweis = new QLabel(QStringLiteral(
            "Geprüft wird, was in diesem Ordner, in seinen FLUX-Ordnern darunter und in einem "
            "FLUX-Ordner eine Ebene höher liegt. Der Ordner bleibt, wie er ist: Es wird nur "
            "ergänzt, was fehlt."));
        bildOrdnerHinweis->setWordWrap(true);
        bildOrdnerHinweis->setStyleSheet(hinweisTextFarbe(this));
        bildLayout->addWidget(bildOrdnerHinweis);
        bildOrdnerBox_->setEnabled(false);
        bildOrdnerKnopf_->setEnabled(false);
        bildOrdnerFeld_->setVisible(false);
        bildOrdnerHinweis->setVisible(false);
        bildOrdnerHinweis_ = bildOrdnerHinweis;
        connect(bildOrdnerBox_, &QCheckBox::toggled, this, [this](bool an) {
            // Wer die Klickbox setzt, will einen Ordner zeigen: der Dialog kommt ohne extra Klick.
            if (an)
                bildOrdnerDialog();
            bildOrdnerSichtbarkeit();
            fluxStatusAktualisieren();
            auswahlGeaendert();
        });
        connect(bildOrdnerKnopf_, &QPushButton::clicked, this, [this]() {
            bildOrdnerDialog();
            fluxStatusAktualisieren();
            auswahlGeaendert();
        });
        // Von Hand eingetippt oder korrigiert — dieselbe Prüfung wie im Dialog.
        connect(bildOrdnerFeld_, &QLineEdit::editingFinished, this, [this]() {
            bildOrdnerPruefen(bildOrdnerFeld_->text().trimmed());
            fluxStatusAktualisieren();
            auswahlGeaendert();
        });

        auto *fluxZeile = new QHBoxLayout;
        flux3Radio_ = new QRadioButton(QStringLiteral("FLUX.3 Klein (10,3 GB — Standard)"));
        flux2Radio_ = new QRadioButton(QStringLiteral("FLUX.2 Klein 9B (liegt schon hier)"));
        fluxZeile->addWidget(flux3Radio_);
        fluxZeile->addWidget(flux2Radio_);
        fluxZeile->addStretch();
        bildLayout->addLayout(fluxZeile);
        auto *fassungText = new QLabel(QStringLiteral(
            "FLUX.3 ist die neuere Fassung und steht voraus. FLUX.2 wird nur angeboten, wenn "
            "seine Modelle auf diesem Rechner schon vollständig liegen — dann bleibt alles "
            "liegen, wie es ist, und es wird nichts geladen."));
        fassungText->setWordWrap(true);
        fassungText->setStyleSheet(hinweisTextFarbe(this));
        bildLayout->addWidget(fassungText);
        fluxStatusAnzeige_ = new QLabel;
        fluxStatusAnzeige_->setWordWrap(true);
        fluxStatusAnzeige_->setStyleSheet(hinweisTextFarbe(this));
        bildLayout->addWidget(fluxStatusAnzeige_);
        fluxStatusAnzeige_->setVisible(false);
        flux3Radio_->setEnabled(false);
        flux2Radio_->setEnabled(false);
        flux2Radio_->setVisible(false);
        connect(bildCheck_, &QCheckBox::toggled, this, [this](bool an) {
            flux3Radio_->setEnabled(an);
            flux2Radio_->setEnabled(an);
            if (!an) {
                flux3Radio_->setChecked(false);
                flux2Radio_->setChecked(false);
            } else if (!flux3Radio_->isChecked() && !flux2Radio_->isChecked()) {
                flux3Radio_->setChecked(true);       // Standard, wenn nichts gewählt ist
            }
            // Der Modellordner gehört zur Bild-Erzeugung: ohne sie wird nichts eingeladen.
            bildOrdnerSichtbarkeit();
            fluxStatusAktualisieren();
            auswahlGeaendert();
        });
        connect(flux3Radio_, &QRadioButton::toggled, this, &InstallerWindow::auswahlGeaendert);
        connect(flux2Radio_, &QRadioButton::toggled, this, &InstallerWindow::auswahlGeaendert);
        layout->addWidget(bildKasten);

        // Die Statuszeilen stehen gleich beim Aufbau: eine Engine kann vorausgewählt sein,
        // und der Modellordner zeigt auch ohne Engine schon seinen Standardort.
        engineStatusAktualisieren();
        modellStatusAktualisieren();
        fluxStatusAktualisieren();

        layout->addStretch();
        return seite;
    }

    // ── Was die Klickboxen über diesen Rechner sagen ──────────────────────────────
    // Die Nachschau beim Start hat einmal geschaut. Ein Klick prüft neu: der Nutzer kann
    // in der Zwischenzeit etwas installiert oder einen Server angelassen haben.

    // Was die Suche für die gerade gewählte Engine ergeben hat.
    const EngineFund *gewählterFund() const
    {
        QString schlüssel;
        if (llamaRadio_ && llamaRadio_->isChecked())
            schlüssel = QStringLiteral("llama");
        else if (strataRadio_ && strataRadio_->isChecked())
            schlüssel = QStringLiteral("strata");
        else if (ollamaRadio_ && ollamaRadio_->isChecked())
            schlüssel = QStringLiteral("ollama");
        else if (lmstudioRadio_ && lmstudioRadio_->isChecked())
            schlüssel = QStringLiteral("lmstudio");
        if (schlüssel.isEmpty())
            return nullptr;
        for (const EngineFund &fund : engineFunde_) {
            if (fund.schlüssel == schlüssel)
                return &fund;
        }
        return nullptr;
    }

    void engineStatusAktualisieren()
    {
        if (!engineStatusAnzeige_)
            return;
        const EngineFund *fund = gewählterFund();
        if (!fund) {
            engineStatusAnzeige_->setText(QStringLiteral("Keine Engine gewählt — es wird nichts eingerichtet."));
            engineStatusAnzeige_->setVisible(true);
            return;
        }

        QStringList zeilen;
        if (fund->installiert) {
            zeilen << QStringLiteral("%1 ist installiert — %2: %3")
                          .arg(fund->anzeige, fund->fundArt,
                               fund->pfade.isEmpty() ? QStringLiteral("Fundort unbekannt") : fund->pfade.first());
        } else if (fremdeEngine(fund->schlüssel)) {
            zeilen << QStringLiteral("%1 ist nicht installiert — ein fremder Server wird nicht installiert").arg(fund->anzeige);
        } else {
            zeilen << QStringLiteral("%1 ist nicht installiert — es wird installiert").arg(fund->anzeige);
        }

        // Ob sie läuft, wird bei jedem Klick neu geprüft — nicht aus der Suche übernommen.
        // Ein Server auf derselben Portnummer zählt nur für den, dem der Prozess gehört.
        const QStringList ports = programmPortsFuer(fund->schlüssel);
        QString adresse;
        QString fremder;
        for (const QString &basis : ports) {
            QNetworkAccessManager verwalter;
            const QString besitzer = portBesitzer(verwalter, basis);
            if (besitzer == fund->schlüssel) {
                adresse = basis;
                break;
            }
            if (besitzer == QLatin1String("nicht zuzuordnen") && fremder.isEmpty())
                fremder = basis;
        }
        if (!adresse.isEmpty())
            zeilen << QStringLiteral("%1 läuft — Server antwortet auf %2").arg(fund->anzeige, adresse);
        else if (!fremder.isEmpty())
            zeilen << QStringLiteral("%1 läuft nicht — auf %2 antwortet ein Server, aber er gehört zu einem anderen Programm")
                          .arg(fund->anzeige, fremder);
        else
            zeilen << QStringLiteral("%1 läuft nicht — auf %2 antwortet nichts").arg(fund->anzeige, ports.join(QStringLiteral(", ")));

        if (!fund->modellOrdner.isEmpty())
            zeilen << QStringLiteral("Modellordner aus der Konfiguration: %1").arg(fund->modellOrdner.join(QStringLiteral(", ")));

        engineStatusAnzeige_->setText(zeilen.join(QLatin1Char('\n')));
        engineStatusAnzeige_->setVisible(true);
    }

    // Der Modellordner, den die Routine nimmt: der gewählte eigene Ordner, sonst der
    // aus der Konfiguration gefundene, sonst der Standardordner der gewählten Engine.
    QString modellOrdnerAktuell() const
    {
        if (ordnerEigenRadio_ && ordnerEigenRadio_->isChecked() && !ordnerWaehl_.isEmpty())
            return ordnerWaehl_;
        const EngineFund *fund = gewählterFund();
        if (!fund)
            return QString();
        if (!fund->modellOrdner.isEmpty())
            return fund->modellOrdner.first();
        return standardModellOrdnerFuer(fund->schlüssel);
    }

    // Aufgezählt wird nur dieser eine Ordner — ein Durchsuchen des Dateisystems findet
    // nicht statt. Gewertet wird wie in der Routine: .gguf ist ein Modell, ein Name mit
    // mmproj ist das Zusatzmodell, das Bilder versteht.
    QString modelleImOrdnerText(const QString &ordner) const
    {
        QDir basis(ordner);
        if (!basis.exists())
            return QStringLiteral("Dieser Ordner existiert noch nicht — er wird bei der Einrichtung angelegt.");

        const QStringList gguf = basis.entryList({QStringLiteral("*.gguf")}, QDir::Files, QDir::Name);
        QStringList modelle, zusatz;
        for (const QString &name : gguf) {
            if (name.contains(QStringLiteral("mmproj"), Qt::CaseInsensitive))
                zusatz << name;
            else
                modelle << name;
        }

        QStringList zeilen;
        if (modelle.isEmpty())
            zeilen << QStringLiteral("In diesem Ordner liegt noch kein Modell (.gguf).");
        else {
            zeilen << QStringLiteral("Modelle in diesem Ordner: %1").arg(modelle.size());
            const int gezeigt = qMin(modelle.size(), 6);
            for (int i = 0; i < gezeigt; ++i)
                zeilen << QStringLiteral("   %1").arg(modelle.at(i));
            if (modelle.size() > gezeigt)
                zeilen << QStringLiteral("   … und %1 weitere").arg(modelle.size() - gezeigt);
        }
        if (!zusatz.isEmpty())
            zeilen << QStringLiteral("Zusatzmodelle für Bilder (mmproj): %1").arg(zusatz.size());
        const QStringList fluxOrdner = basis.entryList({QStringLiteral("flux-*")}, QDir::Dirs | QDir::NoDotAndDotDot);
        if (!fluxOrdner.isEmpty())
            zeilen << QStringLiteral("Ordner mit Bildmodellen: %1").arg(fluxOrdner.join(QStringLiteral(", ")));
        return zeilen.join(QLatin1Char('\n'));
    }

    void modellStatusAktualisieren()
    {
        if (!ordnerAnzeige_)
            return;
        const QString ordner = modellOrdnerAktuell();
        if (ordner.isEmpty()) {
            ordnerAnzeige_->setVisible(false);
            return;
        }
        ordnerAnzeige_->setText(QStringLiteral("Modellordner: %1\n%2").arg(ordner, modelleImOrdnerText(ordner)));
        ordnerAnzeige_->setVisible(true);
    }

    // Bild-Erzeugung: dieselben Stufen wie bei den Engines — übliche Ordner, ein
    // Home-Durchgang, die Dateien, die von einer Bild-Erzeugung erzählen. Gezeigt wird
    // der Fund und was daraus folgt, nicht eine Vermutung über den Bauordner von Horst.
    void fluxStatusAktualisieren()
    {
        if (!fluxStatusAnzeige_)
            return;
        if (!bildGesucht_) {
            fluxStatusAnzeige_->setVisible(false);   // vor dem Suchen steht hier nichts Echtes
            return;
        }
        // Ein gezeigter Ordner zählt mehr als die Suche: die Suche findet nur, was in einer
        // Datei nachzulesen ist, und was der Nutzer zeigt, weiß er. Nach sd-cli wird trotzdem
        // die Suche gefragt — das hängt nicht am Modellordner.
        const bool gezeigt = bildOrdnerBox_->isChecked() && !bildOrdnerWaehl_.isEmpty();
        const FluxFund &fund = gezeigt ? bildOrdnerFund_ : fluxFund_;
        QStringList zeilen;
        if (fluxFund_.cliGefunden)
            zeilen << QStringLiteral("sd-cli ist schon da (%1): %2").arg(fluxFund_.cliFundArt, fluxFund_.cliPfad);
        else
            zeilen << QStringLiteral("Auf diesem Rechner wurde kein sd-cli gefunden — "
                                     "stable-diffusion.cpp wird geholt und hier gebaut.");
        if (gezeigt) {
            zeilen << QStringLiteral("Gezeigter Modellordner: %1").arg(bildOrdnerWaehl_);
            if (!bildOrdnerGrund_.isEmpty() && bildOrdnerGrund_ != bildOrdnerWaehl_)
                zeilen << QStringLiteral("Die Modelldateien liegen eine Ebene höher: %1").arg(bildOrdnerGrund_);
            if (fund.modelle.isEmpty())
                zeilen << QStringLiteral("In diesem Ordner und eine Ebene darüber wurde noch kein FLUX-Bauteil "
                                        "gefunden — was fehlt, wird dort hingeschrieben.");
            // Die Modelle sollen dorthin, und dieses Konto lädt sie herunter: ohne Schreibrecht
            // fällt das erst mitten in der Einrichtung auf.
            if (!QFileInfo(bildOrdnerWaehl_).isWritable())
                zeilen << QStringLiteral("Achtung: %1 kann von diesem Konto nicht beschrieben werden — die "
                                        "Modelle sollen dort hin, der Ordner braucht also Schreibrecht.")
                              .arg(bildOrdnerWaehl_);
        } else if (!fluxFund_.modellOrdner.isEmpty())
            zeilen << QStringLiteral("Bildmodelle liegen in: %1")
                          .arg(fluxFund_.modellOrdner.join(QStringLiteral(", ")));
        else
            zeilen << QStringLiteral("Es wurde kein Ordner mit Bildmodellen gefunden.");
        for (const QString &zeile : fund.modelle)
            zeilen << zeile;
        if (fund.flux3Da)
            zeilen << QStringLiteral("FLUX.3 liegt schon vollständig hier — es wird nichts geladen.");
        else if (!fund.fehlend.isEmpty())
            zeilen << QStringLiteral("Für FLUX.3 zu holen, zusammen %1:").arg(groessenAngabe(fund.fehlendByte))
                   << QStringLiteral("   ") + fund.fehlend.join(QStringLiteral("\n   "));
        if (fund.flux2Da)
            zeilen << QStringLiteral("FLUX.2 liegt vollständig hier — kann weiterbenutzt werden.");
        fluxStatusAnzeige_->setText(zeilen.join(QLatin1Char('\n')));
        fluxStatusAnzeige_->setVisible(true);

        // FLUX.2 wird angeboten, sobald irgendwo eine vollständige Bestückung liegt — auch in
        // einem gezeigten Ordner. Fällt sie weg, darf die Fassungswahl nicht ins Leere laufen.
        const bool flux2Da = fluxFund_.flux2Da || fund.flux2Da;
        flux2Radio_->setVisible(flux2Da);
        flux2Radio_->setEnabled(bildCheck_->isChecked() && flux2Da);
        if (!flux2Da && flux2Radio_->isChecked())
            flux3Radio_->setChecked(true);
    }

    Antworten antwortenSammeln() const
    {
        Antworten antworten;
        antworten.engine = strataRadio_->isChecked()    ? QStringLiteral("strata")
                          : llamaRadio_->isChecked()    ? QStringLiteral("llama")
                          : ollamaRadio_->isChecked()   ? QStringLiteral("ollama")
                          : lmstudioRadio_->isChecked() ? QStringLiteral("lmstudio")
                                                        : QString();
        antworten.bild = bildCheck_->isChecked();
        antworten.ordnerModus = ordnerEigenRadio_->isChecked() ? QStringLiteral("eigen")
                                                               : QStringLiteral("standard");
        antworten.ordner = antworten.ordnerModus == QLatin1String("eigen") ? ordnerWaehl_ : QString();
        antworten.fluxFassung = flux3Radio_->isChecked() ? QStringLiteral("flux3")
                                 : flux2Radio_->isChecked() ? QStringLiteral("flux2")
                                                            : QString();
        const EngineFund *fund = gewählterFund();
        if (fund) {
            antworten.serverAdresse = fund->adresse;
            if (!fund->modellOrdner.isEmpty())
                antworten.modellVorschlag = fund->modellOrdner.first();
        }
        // Was die Bildersuche ergeben hat, geht genauso mit: das gefundene sd-cli und der
        // Ordner, in dem die FLUX-Modelle schon liegen. Die Routine baut und lädt dann nur,
        // was fehlt.
        antworten.sdCliPfad = fluxFund_.cliPfad;
        antworten.bildOrdner = fluxFund_.grundOrdner;
        if (antworten.bildOrdner.isEmpty() && !fluxFund_.modellOrdner.isEmpty())
            antworten.bildOrdner = fluxFund_.modellOrdner.first();
        // Ein gezeigter Ordner geht vor: der Nutzer weiß, wo seine Modelle liegen, und die
        // Suche hat es nicht aus einer Datei lesen können. Genannt wird der Ordner, der die
        // Modelle enthält — eine Ebene höher, wenn die Funddatei in einem FLUX-Ordner lag.
        if (bildOrdnerBox_->isChecked() && !bildOrdnerWaehl_.isEmpty())
            antworten.bildOrdner = bildOrdnerGrund_.isEmpty() ? bildOrdnerWaehl_ : bildOrdnerGrund_;
        return antworten;
    }

    void buildUi()
    {
        auto *root = new QVBoxLayout(this);
        root->setContentsMargins(0, 0, 0, 0);
        root->setSpacing(0);

        // Kopfbereich mit Icon und Titel
        auto *header = new QWidget;
        header->setStyleSheet(QStringLiteral("background: palette(base);"));
        auto *headerLayout = new QHBoxLayout(header);
        headerLayout->setContentsMargins(20, 18, 20, 18);
        headerLayout->setSpacing(14);

        auto *icon = new QLabel;
        icon->setPixmap(QPixmap(QStringLiteral(":/icon.png"))
                            .scaled(56, 56, Qt::KeepAspectRatio, Qt::SmoothTransformation));
        headerLayout->addWidget(icon);

        auto *titles = new QVBoxLayout;
        titles->setSpacing(2);
        auto *title = new QLabel(QStringLiteral("Horst %1").arg(payload_.version));
        QFont titleFont = title->font();
        titleFont.setPointSize(titleFont.pointSize() + 5);
        titleFont.setBold(true);
        title->setFont(titleFont);
        titles->addWidget(title);
        auto *subtitle = new QLabel(QStringLiteral("Dein Linux-Assistent"));
        subtitle->setStyleSheet(hinweisTextFarbe(this));
        titles->addWidget(subtitle);
        headerLayout->addLayout(titles);
        headerLayout->addStretch();
        root->addWidget(header);

        auto *line = new QFrame;
        line->setFrameShape(QFrame::HLine);
        line->setFrameShadow(QFrame::Sunken);
        root->addWidget(line);

        // Hauptbereich: zwei Seiten. Seite 0 ist die Ankündigung, Seite 1 die Klickboxen.
        stacked_ = new QStackedWidget;

        auto *bodySeite = new QWidget;
        auto *body = new QVBoxLayout(bodySeite);
        body->setContentsMargins(20, 20, 20, 16);
        body->setSpacing(12);

        message_ = new QLabel;
        message_->setWordWrap(true);
        if (horstPaket_.installiert) {
            message_->setText(QStringLiteral(
                "Horst %1 ist auf diesem Rechner schon installiert.\n\n"
                "Du kannst Horst nur aktualisieren: das Paket wird ersetzt, und die Dateien, "
                "die Horst ausliefert, kommen auf den Stand dieser Fassung. Engine, Modellordner "
                "und Bild-Modelle bleiben, wie sie sind — es wird nichts neu eingerichtet und "
                "nichts gefragt.\n\n"
                "Oder du installierst von Grund auf neu und richtest alles noch einmal ein.\n\n"
                "Danach fragt dein System einmal nach deinem Passwort.").arg(horstPaket_.fassung));
        } else {
            message_->setText(QStringLiteral(
                "Horst wird auf deinem System installiert. Alle benötigten Programme "
                "werden dabei automatisch mitinstalliert.\n\n"
                "Zuerst fragt dieses Fenster, was eingerichtet werden soll. Danach fragt "
                "dein System einmal nach deinem Passwort."));
        }
        body->addWidget(message_);

        // Die Wegwahl. Sie gibt es nur, wenn Horst hier schon installiert ist, und keine der
        // beiden ist vorausgewählt: welcher Weg geht, soll dieser Rechner nicht von selbst
        // entscheiden. Der Knopf unten rechts wird erst frei, wenn eine gewählt ist.
        wegKasten_ = new QWidget;
        auto *weg = new QVBoxLayout(wegKasten_);
        weg->setContentsMargins(0, 0, 0, 0);
        weg->setSpacing(8);

        horstStatusAnzeige_ = new QLabel;
        horstStatusAnzeige_->setWordWrap(true);
        horstStatusAnzeige_->setStyleSheet(hinweisTextFarbe(this));
        horstStatusAnzeige_->setText(horstPaket_.gleicheFassung
            ? QStringLiteral("Diese Datei bringt dieselbe Fassung (%1). Aktualisieren geht "
                             "trotzdem: die Dateien, die Horst ausliefert, werden dabei auf "
                             "ihren Stand zurückgesetzt.")
                             .arg(horstPaket_.fassung)
            : QStringLiteral("Diese Datei bringt %1 — installiert ist %2.")
                  .arg(payload_.version, horstPaket_.fassung));
        weg->addWidget(horstStatusAnzeige_);

        wegGruppe_ = new QButtonGroup(this);
        updateRadio_ = new QRadioButton(QStringLiteral("Nur Horst aktualisieren"));
        neuRadio_ = new QRadioButton(QStringLiteral("Neu installieren und einrichten"));
        wegGruppe_->addButton(updateRadio_);
        wegGruppe_->addButton(neuRadio_);
        connect(updateRadio_, &QRadioButton::toggled, this, &InstallerWindow::wegGeaendert);
        connect(neuRadio_, &QRadioButton::toggled, this, &InstallerWindow::wegGeaendert);
        weg->addWidget(updateRadio_);
        weg->addWidget(neuRadio_);

        wegKasten_->setVisible(horstPaket_.installiert);
        body->addWidget(wegKasten_);

        progress_ = new QProgressBar;
        progress_->setVisible(false);
        body->addWidget(progress_);

        status_ = new QLabel;
        status_->setVisible(false);
        status_->setStyleSheet(hinweisTextFarbe(this));
        body->addWidget(status_);

        // Die Frage der Einrichtungsroutine. Sie steht in ihrer Fortschrittsdatei, die
        // dieses Fenster jede Sekunde liest, und wird hier beantwortet: der Nutzer schaut
        // auf dieses Fenster, während die Routine in ihrem Terminalfenster arbeitet.
        frageKasten_ = new QFrame;
        frageKasten_->setFrameShape(QFrame::StyledPanel);
        auto *frageLayout = new QVBoxLayout(frageKasten_);
        frageLayout->setContentsMargins(12, 10, 12, 10);
        frageLayout->setSpacing(8);
        frageText_ = new QLabel;
        frageText_->setWordWrap(true);
        frageText_->setTextFormat(Qt::PlainText);
        frageLayout->addWidget(frageText_);
        frageOptionLayout_ = new QVBoxLayout;
        frageOptionLayout_->setSpacing(6);
        frageLayout->addLayout(frageOptionLayout_);
        frageFreifeld_ = new QLineEdit;
        frageFreifeld_->setVisible(false);
        frageFreifeld_->setPlaceholderText(QStringLiteral("antworten und mit Enter senden"));
        connect(frageFreifeld_, &QLineEdit::returnPressed, this, &InstallerWindow::frageFreitextSenden);
        frageLayout->addWidget(frageFreifeld_);
        frageKasten_->setVisible(false);
        body->addWidget(frageKasten_);

        detailsToggle_ = new QCheckBox(QStringLiteral("Technische Details anzeigen"));
        detailsToggle_->setVisible(false);
        connect(detailsToggle_, &QCheckBox::toggled, this, &InstallerWindow::toggleDetails);
        body->addWidget(detailsToggle_);

        details_ = new QTextEdit;
        details_->setReadOnly(true);
        details_->setVisible(false);
        details_->setMinimumHeight(160);
        details_->setFontFamily(QStringLiteral("monospace"));
        body->addWidget(details_);

        body->addStretch();
        stacked_->addWidget(bodySeite);
        stacked_->addWidget(einrichtungsSeite());
        root->addWidget(stacked_);

        // Knopfleiste
        auto *buttons = new QHBoxLayout;
        buttons->setContentsMargins(20, 0, 20, 20);
        buttons->addStretch();
        cancelButton_ = new QPushButton(QStringLiteral("Abbrechen"));
        connect(cancelButton_, &QPushButton::clicked, this, &InstallerWindow::knopfAbbrechen);
        buttons->addWidget(cancelButton_);
        installButton_ = new QPushButton(QStringLiteral("Installieren"));
        installButton_->setDefault(true);
        connect(installButton_, &QPushButton::clicked, this, &InstallerWindow::hauptKnopf);
        buttons->addWidget(installButton_);
        root->addLayout(buttons);

        // Ist Horst installiert, soll nichts anfangen, bevor ein Weg gewählt ist.
        installButton_->setEnabled(!horstPaket_.installiert);
    }

    void showSuccess()
    {
        if (nurUpdate_) {
            // Was erneuert wurde, sagt Horst selbst — es steht in den technischen Details,
            // die während der Auslieferung mitgelaufen sind. Das Fenster zählt nichts nach.
            message_->setText(QStringLiteral(
                "Horst ist aktualisiert.\n\n"
                "Engine, Modellordner und Bild-Modelle sind unberührt. Welche Dateien erneuert "
                "wurden, steht unter \"Technische Details\"; die früheren Fassungen liegen in "
                "%1/.local/share/horsti/erneuert-vorher/.").arg(QDir::homePath()));
            detailsToggle_->setVisible(true);
            detailsToggle_->setChecked(true);
        } else {
            message_->setText(QStringLiteral(
                "Horst wurde erfolgreich installiert.\n\n"
                "Du findest ihn ab sofort in deinem Startmenü."));
            detailsToggle_->setVisible(false);
            details_->setVisible(false);
        }
        installButton_->setVisible(false);
        cancelButton_->setEnabled(true);
        cancelButton_->setText(QStringLiteral("Fertig"));
        cancelButton_->setDefault(true);
    }

    void showFailure(const QString &text, const QString &detail)
    {
        message_->setText(text);
        if (!detail.isEmpty()) {
            details_->setPlainText(detail);
            detailsToggle_->setVisible(true);
        }
        cancelButton_->setEnabled(true);
        cancelButton_->setText(QStringLiteral("Schließen"));
    }

    void allowRetry()
    {
        installButton_->setEnabled(true);
        installButton_->setText(QStringLiteral("Erneut versuchen"));
        // Nach einem Misserfolg darf der Weg noch einmal gewählt werden — auch der Wechsel
        // vom Update zur vollständigen Neuinstallation.
        if (horstPaket_.installiert && wegKasten_) {
            updateRadio_->setEnabled(true);
            neuRadio_->setEnabled(true);
        }
    }

    QString exePath_;
    QString packagePath_;
    int aptGesamt_ = 0;      // „N newly installed" von apt, 0 ohne diese Zeile
    int aptErledigt_ = 0;    // „Setting up …"-Zeilen, die schon gesehen wurden
    bool sudoGeholt_ = false; // sudo -v läuft genau einmal in diesem Installer
    QString log_;
    QString startMeldung_;   // was horst --einrichtung über seinen Misserfolg selbst sagt
    Payload payload_;
    Nachschau fund_;
    QProcess *process_ = nullptr;
    QProcess *routine_ = nullptr;
    QTimer *fortschrittsTimer_ = nullptr;
    QString fortschrittsDatei_;
    qint64 fortschrittsPosition_ = 0;
    bool einrichtungLaeuft_ = false;

    // Der Fragekanal der Einrichtung (Protokoll siehe horsti_einrichtung.sh): Fragen stehen
    // in der Fortschrittsdatei, Antworten schreibt dieses Fenster in die Antwortdatei, und
    // die Herzdatei ist bei jedem Nachlesen das Lebenszeichen, das die Routine prüft.
    QString frageAntwortDatei_;
    QString fensterHerzDatei_;
    int frageId_ = 0;
    QFrame *frageKasten_ = nullptr;
    QLabel *frageText_ = nullptr;
    QVBoxLayout *frageOptionLayout_ = nullptr;
    QLineEdit *frageFreifeld_ = nullptr;

    // Der Update-Weg: was an Horst schon gesetzt ist, welcher Weg gewählt wurde, und was die
    // Auslieferung über die erneuerten Dateien gemeldet hat.
    HorstPaket horstPaket_;
    bool nurUpdate_ = false;
    bool auslieferungLaeuft_ = false;
    QString auslieferungMeldung_;
    QProcess *auslieferung_ = nullptr;

    QLabel *message_ = nullptr;
    QLabel *status_ = nullptr;
    QProgressBar *progress_ = nullptr;
    QCheckBox *detailsToggle_ = nullptr;
    QTextEdit *details_ = nullptr;
    QPushButton *installButton_ = nullptr;
    QPushButton *cancelButton_ = nullptr;

    QWidget *wegKasten_ = nullptr;             // die Wegwahl, nur bei installiertem Horst
    QButtonGroup *wegGruppe_ = nullptr;
    QRadioButton *updateRadio_ = nullptr;      // „Nur Horst aktualisieren"
    QRadioButton *neuRadio_ = nullptr;         // „Neu installieren und einrichten"
    QLabel *horstStatusAnzeige_ = nullptr;     // installierte Fassung gegen diese Fassung

    QStackedWidget *stacked_ = nullptr;
    QButtonGroup *engineGruppe_ = nullptr;
    QRadioButton *llamaRadio_ = nullptr;
    QRadioButton *strataRadio_ = nullptr;
    QRadioButton *ollamaRadio_ = nullptr;
    QRadioButton *lmstudioRadio_ = nullptr;
    QLabel *fundListe_ = nullptr;
    QVector<EngineFund> engineFunde_;
    QRadioButton *ordnerStandardRadio_ = nullptr;
    QRadioButton *ordnerEigenRadio_ = nullptr;
    QCheckBox *bildCheck_ = nullptr;
    QRadioButton *flux3Radio_ = nullptr;
    QRadioButton *flux2Radio_ = nullptr;
    FluxFund fluxFund_;                  // was die Bildersuche auf diesem Rechner gefunden hat
    QCheckBox *bildOrdnerBox_ = nullptr;     // „Bildmodelle liegen schon vor — ich zeige den Ordner"
    QPushButton *bildOrdnerKnopf_ = nullptr; // der Ordnerdialog dazu
    QLineEdit *bildOrdnerFeld_ = nullptr;    // der gezeigte Ordner, auch von Hand einzutippen
    QLabel *bildOrdnerHinweis_ = nullptr;    // was mit dem gezeigten Ordner geschieht
    QString bildOrdnerWaehl_;                // der gezeigte Ordner, gesäubert
    QString bildOrdnerGrund_;                // der Ordner, der der Einrichtungsroutine genannt wird
    FluxFund bildOrdnerFund_;                // was in dem gezeigten Ordner liegt
    bool bildGesucht_ = false;           // die Suche ist erst beim Klick auf „Installieren" da
    bool sucheLaeuft_ = false;           // die Suche ist mitten drin — Knöpfe sind außer Kraft
    qint64 suchDauer_ = 0;               // wie lang die Suche auf diesem Rechner gedauert hat
    QLabel *ordnerAnzeige_ = nullptr;
    QLabel *engineStatusAnzeige_ = nullptr;
    QLabel *fluxStatusAnzeige_ = nullptr;
    QString ordnerWaehl_;

    QElapsedTimer arbeitsZeit_;
};

int main(int argc, char *argv[])
{
    QApplication app(argc, argv);
    app.setApplicationName(QStringLiteral("Horst Installer"));
    InstallerWindow window;
    window.show();
    return app.exec();
}

#include "horst-installer.moc"
