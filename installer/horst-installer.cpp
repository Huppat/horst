// Doppelklick-Installer für Arch/CachyOS.
//
// Das fertige Programm trägt das komplette pacman-Paket am Dateiende, gefolgt von einem
// 64-Byte-Footer (siehe Footer-Struct). Dadurch gibt es für den Nutzer nur EINE Datei:
// doppelklicken, "Installieren" drücken, fertig. Zusammengesetzt wird das in
// build-installer-arch.sh — dieses Programm allein enthält noch kein Paket.

#include <QApplication>
#include <QButtonGroup>
#include <QCheckBox>
#include <QCloseEvent>
#include <QDir>
#include <QElapsedTimer>
#include <QEventLoop>
#include <QFile>
#include <QFileDialog>
#include <QFileInfo>
#include <QFrame>
#include <QGroupBox>
#include <QHBoxLayout>
#include <QLabel>
#include <QNetworkAccessManager>
#include <QNetworkReply>
#include <QNetworkRequest>
#include <QPixmap>
#include <QProcess>
#include <QProgressBar>
#include <QPushButton>
#include <QRadioButton>
#include <QRegularExpression>
#include <QStackedWidget>
#include <QStringList>
#include <QTextEdit>
#include <QTextStream>
#include <QTimer>
#include <QVBoxLayout>
#include <QWidget>

#include <cstdint>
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

// Pacman gibt es nur auf Arch; woanders bleibt die Antwort leer und zählt nicht.
bool paketDa(const QString &name)
{
    return !laufAusgeben(QStringLiteral("pacman"), {QStringLiteral("-Q"), name}).isEmpty();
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
                 || paketDa(QStringLiteral("llama-cpp"));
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

// Der erste Port, der antwortet, ist der benutzte. Benannt wird der Dienst dahinter nur,
// wenn er auf diesem Rechner auch als solcher gefunden wurde — antwortet etwas aus einer
// unbekannten Form, bleibt der Name leer und die Adresse wird trotzdem benutzt.
void serverNachschau(Nachschau *n)
{
    struct Ziel {
        const char *basis;
        const char *dienst;
        bool Nachschau::*gefunden;
    };
    static const Ziel ziele[] = {
        {"http://127.0.0.1:8080", "strata", &Nachschau::strataDa},
        {"http://127.0.0.1:11434", "ollama", &Nachschau::ollamaDa},
        {"http://127.0.0.1:1234", "lmstudio", &Nachschau::lmstudioDa},
    };

    QNetworkAccessManager verwalter;
    for (const Ziel &ziel : ziele) {
        const QString basis = QString::fromLatin1(ziel.basis);
        if (!portAntwortet(verwalter, basis + QStringLiteral("/v1/models")))
            continue;
        n->laufendeAdresse = basis;
        if (n->*(ziel.gefunden))
            n->laufenderDienst = QString::fromLatin1(ziel.dienst);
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
    QString engine;        // "strata" | "llama"
    bool bild = false;
    QString ordnerModus;   // "standard" | "eigen"
    QString ordner;        // leer bei "standard"
    QString fluxFassung;   // "voll" | "klein"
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

    const QString target =
        QStringLiteral("/var/tmp/horst-%1-installer.pkg.tar.zst").arg(payload.version);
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
        // Die Routine läuft in einem echten Terminalfenster, ihr Fortschritt kommt deshalb
        // nicht in diesen Prozess, sondern in eine Datei, die hier nachgelesen wird.
        fortschrittsDatei_ = QDir::homePath() + QStringLiteral("/.local/share/horsti/einrichtung-fortschritt.txt");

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
        // Während pacman läuft darf das Fenster nicht weg — ein halb installiertes
        // System wäre für den Anfänger nicht mehr zu reparieren. Dasselbe gilt für die
        // Einrichtung: ihr Fortschritt steht in diesem Fenster, und ihr Ende wird hier
        // abgewartet.
        if ((process_ && process_->state() != QProcess::NotRunning) || einrichtungLaeuft_) {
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
        // nicht schreiben, bleibt pacman aus — es wird nichts installiert, was niemand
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

        QString error;
        packagePath_ = extractPackage(exePath_, payload_, &error);
        if (packagePath_.isEmpty()) {
            showFailure(error, QString());
            return;
        }

        installButton_->setEnabled(false);
        cancelButton_->setEnabled(false);
        progress_->setVisible(true);
        progress_->setRange(0, 0); // unbestimmt, bis pacman den ersten Schritt meldet
        status_->setVisible(true);
        status_->setText(QStringLiteral("Warte auf die Passwortabfrage …"));

        process_ = new QProcess(this);
        process_->setProcessChannelMode(QProcess::MergedChannels);
        connect(process_, &QProcess::readyReadStandardOutput, this, &InstallerWindow::readOutput);
        connect(process_, &QProcess::finished, this, &InstallerWindow::installFinished);

        // pacman löst die Abhängigkeiten selbst aus den Repos auf. --noconfirm ist nötig,
        // weil unter pkexec kein Terminal für Rückfragen zur Verfügung steht.
        //
        // --overwrite: Hat der Nutzer Horst vorher schon einmal an pacman vorbei
        // installiert (z.B. aus einem .deb), liegen dessen Dateien herrenlos im System und
        // pacman bricht mit "existiert im Dateisystem" ab. Die Muster sind bewusst eng auf
        // Horsts eigene Pfade begrenzt — fremde Pakete bleiben unangetastet.
        process_->start(QStringLiteral("pkexec"),
                        {QStringLiteral("pacman"), QStringLiteral("-U"),
                         QStringLiteral("--noconfirm"),
                         QStringLiteral("--overwrite"), QStringLiteral("/opt/Horst/*"),
                         QStringLiteral("--overwrite"), QStringLiteral("/usr/bin/horsti"),
                         QStringLiteral("--overwrite"),
                         QStringLiteral("/usr/share/applications/horsti.desktop"),
                         QStringLiteral("--overwrite"),
                         QStringLiteral("/usr/share/icons/hicolor/*/apps/horsti.png"),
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

        // pacman meldet Schritte als "(3/14) installing gtk3" — daraus Balken und Text.
        static const QRegularExpression step(
            QStringLiteral("\\((\\d+)/(\\d+)\\)\\s+(\\S+)\\s+(\\S+)"));
        auto matches = step.globalMatch(chunk);
        while (matches.hasNext()) {
            const auto match = matches.next();
            const int current = match.captured(1).toInt();
            const int total = match.captured(2).toInt();
            if (total > 0) {
                progress_->setRange(0, total);
                progress_->setValue(current);
                status_->setText(QStringLiteral("Installiere %1 …").arg(match.captured(4)));
            }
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
            startEinrichtung();
            return;
        }

        // 126/127 = polkit hat die Ausführung abgelehnt, praktisch immer ein Klick auf
        // "Abbrechen" im Passwortdialog.
        if (exitCode == 126 || exitCode == 127) {
            showFailure(QStringLiteral("Die Installation wurde abgebrochen, weil die "
                                       "Passwortabfrage nicht bestätigt wurde."),
                        QString());
            allowRetry();
            return;
        }

        if (log_.contains(QStringLiteral("exists in filesystem"))
            || log_.contains(QStringLiteral("existiert im Dateisystem"))) {
            showFailure(QStringLiteral(
                            "Auf diesem System liegen noch Reste einer früheren "
                            "Horst-Installation, die nicht über die Paketverwaltung "
                            "eingerichtet wurde. Sie müssen einmalig entfernt werden — "
                            "die betroffenen Dateien stehen unter \"Technische Details\"."),
                        log_);
            allowRetry();
            return;
        }

        if (log_.contains(QStringLiteral("target not found"))) {
            showFailure(QStringLiteral(
                            "Es fehlen benötigte Programme, die auf diesem System nicht "
                            "gefunden wurden. Das passiert, wenn die Paketliste veraltet "
                            "ist. Bitte einmal das System aktualisieren und den Installer "
                            "danach erneut starten."),
                        log_);
            allowRetry();
            return;
        }

        showFailure(QStringLiteral("Die Installation ist fehlgeschlagen."), log_);
        allowRetry();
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
    }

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

    // Der Knopf links ist während pacman nur „zu", während der Einrichtung ist er der
    // Ausweg: dieses Fenster kann das Ende der Routine nicht sehen (die läuft in einem
    // eigenen Terminal), also darf es den Nutzer nicht dauerhaft festhalten.
    void knopfAbbrechen()
    {
        if (process_ && process_->state() != QProcess::NotRunning)
            return; // pacman läuft — hier wird nichts abgebrochen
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
        if (stacked_->currentIndex() == 0) {
            zeigeEinrichtung();
            return;
        }
        startInstall();
    }

    void zeigeEinrichtung()
    {
        stacked_->setCurrentIndex(1);
        installButton_->setText(QStringLiteral("Weiter"));
        installButton_->setEnabled(engineGruppe_->checkedButton() != nullptr);
    }

    // Genau eine Engine (E13): ohne gewählte Engine gibt es kein Weiter.
    void auswahlGeaendert()
    {
        if (stacked_->currentIndex() == 1)
            installButton_->setEnabled(engineGruppe_->checkedButton() != nullptr);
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
            ordnerAnzeige_->setVisible(false);
            return;
        }
        const QString gewaehlt = QFileDialog::getExistingDirectory(
            this, QStringLiteral("Ordner für die Modelle wählen"), QDir::homePath());
        if (gewaehlt.isEmpty()) {
            ordnerStandardRadio_->setChecked(true);
            ordnerAnzeige_->setVisible(false);
            return;
        }
        ordnerWaehl_ = gewaehlt;
        ordnerAnzeige_->setText(QStringLiteral("Gewählter Ordner: %1").arg(ordnerWaehl_));
        ordnerAnzeige_->setVisible(true);
    }

private:
    // Die Klickbox-Seite: Fund der Nachschau, Engine, Modellordner, Bild-Erzeugung.
    QWidget *einrichtungsSeite()
    {
        auto *seite = new QWidget;
        auto *layout = new QVBoxLayout(seite);
        layout->setContentsMargins(20, 20, 20, 16);
        layout->setSpacing(12);

        auto *fund = new QLabel(fund_.fundText);
        fund->setWordWrap(true);
        fund->setStyleSheet(QStringLiteral("color: palette(mid);"));
        layout->addWidget(fund);

        auto *engineKasten = new QGroupBox(QStringLiteral("Welche Engine soll laufen?"));
        auto *engineZeile = new QHBoxLayout;
        llamaRadio_ = new QRadioButton(QStringLiteral("llama.cpp"));
        strataRadio_ = new QRadioButton(QStringLiteral("Strata"));
        engineGruppe_ = new QButtonGroup(this);
        engineGruppe_->addButton(llamaRadio_);
        engineGruppe_->addButton(strataRadio_);
        engineZeile->addWidget(llamaRadio_);
        engineZeile->addWidget(strataRadio_);
        engineZeile->addStretch();
        auto *engineLayout = new QVBoxLayout(engineKasten);
        engineLayout->addLayout(engineZeile);
        connect(llamaRadio_, &QRadioButton::toggled, this, &InstallerWindow::auswahlGeaendert);
        connect(strataRadio_, &QRadioButton::toggled, this, &InstallerWindow::auswahlGeaendert);
        // Eine gefundene Engine ist vorausgewählt; zwei gefundene lässt der Nutzer wählen.
        if (fund_.laufenderDienst == QLatin1String("strata")
            || (fund_.strataDa && !fund_.llamaDa)) {
            strataRadio_->setChecked(true);
        } else if (fund_.llamaDa && !fund_.strataDa) {
            llamaRadio_->setChecked(true);
        }
        layout->addWidget(engineKasten);

        auto *ordnerKasten = new QGroupBox(QStringLiteral("Wo liegen die Modelle?"));
        auto *ordnerLayout = new QVBoxLayout(ordnerKasten);
        ordnerStandardRadio_ = new QRadioButton(QStringLiteral("Standardordner des Programms"));
        ordnerEigenRadio_ = new QRadioButton(QStringLiteral("eigenen Ordner wählen oder erstellen"));
        ordnerStandardRadio_->setChecked(true);
        ordnerLayout->addWidget(ordnerStandardRadio_);
        ordnerLayout->addWidget(ordnerEigenRadio_);
        ordnerAnzeige_ = new QLabel;
        ordnerAnzeige_->setWordWrap(true);
        ordnerAnzeige_->setVisible(false);
        ordnerAnzeige_->setStyleSheet(QStringLiteral("color: palette(mid);"));
        ordnerLayout->addWidget(ordnerAnzeige_);
        connect(ordnerEigenRadio_, &QRadioButton::toggled, this, &InstallerWindow::ordnerModusGewaehlt);
        layout->addWidget(ordnerKasten);

        auto *bildKasten = new QGroupBox(QStringLiteral("Bild-Erzeugung"));
        auto *bildLayout = new QVBoxLayout(bildKasten);
        bildCheck_ = new QCheckBox(QStringLiteral("Bild-Erzeugung mit einrichten"));
        bildLayout->addWidget(bildCheck_);
        auto *fluxZeile = new QHBoxLayout;
        fluxVollRadio_ = new QRadioButton(QStringLiteral("große Fassung (24,6 GB)"));
        fluxKleinRadio_ = new QRadioButton(QStringLiteral("kleine Fassung (16,9 GB)"));
        fluxZeile->addWidget(fluxVollRadio_);
        fluxZeile->addWidget(fluxKleinRadio_);
        fluxZeile->addStretch();
        bildLayout->addLayout(fluxZeile);
        fluxVollRadio_->setEnabled(false);
        fluxKleinRadio_->setEnabled(false);
        connect(bildCheck_, &QCheckBox::toggled, this, [this](bool an) {
            fluxVollRadio_->setEnabled(an);
            fluxKleinRadio_->setEnabled(an);
            if (!an) {
                fluxVollRadio_->setChecked(false);
                fluxKleinRadio_->setChecked(false);
            }
            auswahlGeaendert();
        });
        connect(fluxVollRadio_, &QRadioButton::toggled, this, &InstallerWindow::auswahlGeaendert);
        connect(fluxKleinRadio_, &QRadioButton::toggled, this, &InstallerWindow::auswahlGeaendert);
        layout->addWidget(bildKasten);

        layout->addStretch();
        return seite;
    }

    Antworten antwortenSammeln() const
    {
        Antworten antworten;
        antworten.engine = strataRadio_->isChecked()   ? QStringLiteral("strata")
                          : llamaRadio_->isChecked()   ? QStringLiteral("llama")
                                                       : QString();
        antworten.bild = bildCheck_->isChecked();
        antworten.ordnerModus = ordnerEigenRadio_->isChecked() ? QStringLiteral("eigen")
                                                               : QStringLiteral("standard");
        antworten.ordner = antworten.ordnerModus == QLatin1String("eigen") ? ordnerWaehl_ : QString();
        antworten.fluxFassung = fluxVollRadio_->isChecked()  ? QStringLiteral("voll")
                                 : fluxKleinRadio_->isChecked() ? QStringLiteral("klein")
                                                                : QString();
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
        subtitle->setStyleSheet(QStringLiteral("color: palette(mid);"));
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

        message_ = new QLabel(QStringLiteral(
            "Horst wird auf deinem System installiert. Alle benötigten Programme "
            "werden dabei automatisch mitinstalliert.\n\n"
            "Zuerst fragt dieses Fenster, was eingerichtet werden soll. Danach fragt "
            "dein System einmal nach deinem Passwort."));
        message_->setWordWrap(true);
        body->addWidget(message_);

        progress_ = new QProgressBar;
        progress_->setVisible(false);
        body->addWidget(progress_);

        status_ = new QLabel;
        status_->setVisible(false);
        status_->setStyleSheet(QStringLiteral("color: palette(mid);"));
        body->addWidget(status_);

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
    }

    void showSuccess()
    {
        message_->setText(QStringLiteral(
            "Horst wurde erfolgreich installiert.\n\n"
            "Du findest ihn ab sofort in deinem Startmenü."));
        detailsToggle_->setVisible(false);
        details_->setVisible(false);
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
    }

    QString exePath_;
    QString packagePath_;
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

    QLabel *message_ = nullptr;
    QLabel *status_ = nullptr;
    QProgressBar *progress_ = nullptr;
    QCheckBox *detailsToggle_ = nullptr;
    QTextEdit *details_ = nullptr;
    QPushButton *installButton_ = nullptr;
    QPushButton *cancelButton_ = nullptr;

    QStackedWidget *stacked_ = nullptr;
    QButtonGroup *engineGruppe_ = nullptr;
    QRadioButton *llamaRadio_ = nullptr;
    QRadioButton *strataRadio_ = nullptr;
    QRadioButton *ordnerStandardRadio_ = nullptr;
    QRadioButton *ordnerEigenRadio_ = nullptr;
    QCheckBox *bildCheck_ = nullptr;
    QRadioButton *fluxVollRadio_ = nullptr;
    QRadioButton *fluxKleinRadio_ = nullptr;
    QLabel *ordnerAnzeige_ = nullptr;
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
