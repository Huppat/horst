// Doppelklick-Installer für Arch/CachyOS.
//
// Das fertige Programm trägt das komplette pacman-Paket am Dateiende, gefolgt von einem
// 64-Byte-Footer (siehe Footer-Struct). Dadurch gibt es für den Nutzer nur EINE Datei:
// doppelklicken, "Installieren" drücken, fertig. Zusammengesetzt wird das in
// build-installer-arch.sh — dieses Programm allein enthält noch kein Paket.

#include <QApplication>
#include <QCheckBox>
#include <QCloseEvent>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QFrame>
#include <QHBoxLayout>
#include <QLabel>
#include <QPixmap>
#include <QProcess>
#include <QProgressBar>
#include <QPushButton>
#include <QRegularExpression>
#include <QTextEdit>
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

        setWindowTitle(QStringLiteral("Horst installieren"));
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
        // System wäre für den Anfänger nicht mehr zu reparieren.
        if (process_ && process_->state() != QProcess::NotRunning) {
            event->ignore();
            return;
        }
        event->accept();
    }

private slots:
    void startInstall()
    {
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
        const QString chunk = QString::fromUtf8(process_->readAllStandardOutput());
        log_ += chunk;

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
    }

    void installFinished(int exitCode, QProcess::ExitStatus exitStatus)
    {
        QFile::remove(packagePath_);
        progress_->setVisible(false);
        status_->setVisible(false);

        if (exitStatus == QProcess::NormalExit && exitCode == 0) {
            showSuccess();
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

    void toggleDetails(bool visible) { details_->setVisible(visible); }

private:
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

        // Hauptbereich
        auto *body = new QVBoxLayout;
        body->setContentsMargins(20, 20, 20, 16);
        body->setSpacing(12);

        message_ = new QLabel(QStringLiteral(
            "Horst wird auf deinem System installiert. Alle benötigten Programme "
            "werden dabei automatisch mitinstalliert.\n\n"
            "Gleich fragt dein System einmal nach deinem Passwort."));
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
        root->addLayout(body);

        // Knopfleiste
        auto *buttons = new QHBoxLayout;
        buttons->setContentsMargins(20, 0, 20, 20);
        buttons->addStretch();
        cancelButton_ = new QPushButton(QStringLiteral("Abbrechen"));
        connect(cancelButton_, &QPushButton::clicked, this, &QWidget::close);
        buttons->addWidget(cancelButton_);
        installButton_ = new QPushButton(QStringLiteral("Installieren"));
        installButton_->setDefault(true);
        connect(installButton_, &QPushButton::clicked, this, &InstallerWindow::startInstall);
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
    Payload payload_;
    QProcess *process_ = nullptr;

    QLabel *message_ = nullptr;
    QLabel *status_ = nullptr;
    QProgressBar *progress_ = nullptr;
    QCheckBox *detailsToggle_ = nullptr;
    QTextEdit *details_ = nullptr;
    QPushButton *installButton_ = nullptr;
    QPushButton *cancelButton_ = nullptr;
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
