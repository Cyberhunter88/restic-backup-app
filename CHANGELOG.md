# Changelog

## [Unveröffentlicht]

## [0.6.1]

### Geändert
- Abhängigkeiten aktualisiert (u. a. `eframe` 0.38, `gtk` 0.19, `tray-icon` 0.29, `rfd` 0.18, Schlüsselbund-Anbindung mit `zbus` 6). Das beseitigt die Audit-Hinweise zu `glib` (RUSTSEC-2024-0429), `proc-macro-error` und dem zurückgezogenen `field-offset`. Gespeicherte Passwörter bleiben gültig.
- Datum und Uhrzeit über `jiff` statt des nicht mehr gepflegten `chrono` (RUSTSEC-2026-0543); Dateiformate und Anzeige bleiben gleich.
- CI: `actions/checkout` und `actions/upload-artifact` auf v7 (Node.js 24).

## [0.6.0]

### Neu
- Geführte Einrichtung in fünf Schritten: NAS (mit Verbindungstest), Repository (neu oder vorhanden, wird geprüft), Ordner, Zeitplan, erstes Backup. Sie erscheint im Tab „Backup“, solange nichts eingerichtet ist; von Hand geht es weiterhin über „Einstellungen“.
- Wiederherstellen → „Datei suchen“: sucht über alle Sicherungsstände und zeigt zu jeder Datei alle Versionen mit Änderungsdatum und Größe, jede einzeln wiederherstellbar.
- Während eines Backups lassen sich Sicherungsstände ansehen, durchsuchen und vergleichen, und Einstellungen lassen sich bearbeiten (Speichern geht danach). Lesen ist abbrechbar.
- Mit „Älter“ und „Neuer“ durch die Stände blättern; der geöffnete Ordner bleibt dabei stehen.
- Frühere Läufe lassen sich anklicken und zeigen dann den vollen Text.
- Desktop-Meldung am Ende einer Wiederherstellung, wenn das Fenster nicht im Vordergrund ist.
- Strg+S speichert, F5 lädt neu; die Fenstergröße bleibt erhalten.

### Geändert
- Der Zeitplan hat einen Schalter „Automatisch sichern“ statt „Zeitplan aktivieren/entfernen“. Geänderte Zeiten gelten mit „Übernehmen“. Einstellungen und Zeitplan werden getrennt gespeichert, ein Punkt in der Seitenleiste zeigt offene Änderungen.
- „Backup starten“ und Wiederherstellen benutzen immer die gespeicherten Einstellungen, wie der Zeitplan.
- Der Tab „Snapshots“ heißt „Wiederherstellen“, Snapshots heißen in der Oberfläche „Sicherungsstände“. Die Liste ist nach Zeiträumen gegliedert (Heute, Gestern, …); Rechner und Ordner stehen nur noch in den Zeilen, wenn sie sich unterscheiden.
- Dateien zeigen ihr Änderungsdatum; Größen stehen mit Komma („1,5 GB“).
- Schnellauswahl „1× täglich“ steht auf 12:00, weil ein PC nachts meist aus ist. Bestehende Zeitpläne ändern sich nicht.
- Abhängigkeiten: `zbus` und `zvariant` (Desktop-Kommunikation unter Linux) aktualisiert, das schließt bekannte Sicherheitslücken (RUSTSEC-2026-0724, -0740, -0741).

### Behoben
- Die Prüfung des Repositorys benutzte immer die gespeicherten Passwörter, auch wenn gerade neue eingetippt waren.
- Der Zeitplan stand auf „Aktiv“, obwohl geplante Backups scheitern mussten (z. B. Freigabe unter Linux nicht eingerichtet). Jetzt steht dort und im Tab „Backup“ eine Warnung mit dem Grund.
- Wurde der Tab „Snapshots“ zum ersten Mal während eines Backups geöffnet, blieb er bei „Wird geladen …“ und behauptete danach, es gebe keine Snapshots.
- Einige Fehlermeldungen erschienen in Grün.
- „Letztes Backup“ wurde nach zwei Tagen gelb, auch wenn der Zeitplan nur wöchentlich sichert.
- In schmalen Fenstern verdeckten Knöpfe „Vergleichen“, und lange Texte in der Zeitplan-Diagnose liefen aus dem Fenster.

## [0.5.1]

### Behoben
- Wiederherstellen einzelner Dateien oder Ordner mit `[`, `*`, `?` oder (Linux) `\` im Namen, z. B. „Rechnung [2024].pdf“: restic las den Pfad als Muster, stellte nichts oder zu viel wieder her, und die App meldete trotzdem Erfolg. Der Pfad gilt jetzt wörtlich.
- Wurden NAS oder Freigabe in den Einstellungen geändert, sicherte die laufende App unter Linux weiter auf die noch eingebundene alte Freigabe (unter Windows konnte der Zweitname des alten NAS weitergelten). Jetzt wird die alte Freigabe getrennt und die neue verbunden; Snapshot-Liste und Repository-Größe des alten Repositorys verschwinden.
- Räumte ein anderer Rechner gerade auf, scheiterte ein Backup sofort mit „Repository nicht erreichbar“, statt wie vorgesehen auf die Sperre zu warten: Schon der Zugriffstest davor legte eine Sperre an.
- Ging die Uhr beim letzten Backup falsch (Datum in der Zukunft), hielt der Zeitplan bis zu diesem Datum still und ohne Warnung an.
- Abbrechen, nachdem der Snapshot schon geschrieben war, zählt nicht mehr als abgebrochenes Backup.
- Suche nach Namen, die mit `-` beginnen.

### Geändert
- Ein laufendes Zeitplan-Backup zeigt im Fenster Dateien, Menge und Tempo, wenn nicht vorab gezählt wird (Standard). Bisher blieb der Balken bei 0 %.
- Abbrechen eines Zeitplan-Laufs wirkt auch während der Wartezeit auf das NAS sofort.
- Jeder überwachte restic-Aufruf endet bis zu 0,2 s früher; die Snapshot-Liste rechnet bei vielen Snapshots weniger.
- Abhängigkeiten aktualisiert.

## [0.5.0]

### Neu
- Aufbewahrung: Neue Regel „Jährlich“ (`--keep-yearly`), damit auch ältere Stände über Jahre erhalten bleiben. Standard 0 (aus), bestehende Einstellungen ändern sich nicht.
- Einstellungen → Repository: Das Repo-Passwort lässt sich anzeigen und kopieren. Ein Hinweis erinnert daran, es außerhalb des Rechners aufzubewahren (ohne es ist das Backup nicht wiederherstellbar), bis „Ich habe das Passwort sicher aufbewahrt“ bestätigt ist.
- Snapshots → Wartung → „Probe-Wiederherstellung“: holt bis zu 10 zufällige Dateien (je höchstens 8 MiB) des neuesten Snapshots in einen Prüfordner zurück, lässt restic sie prüfen (`--verify`) und löscht sie wieder. Zeitplan-Läufe machen das zusammen mit der regelmäßigen Repository-Prüfung; ein Fehlschlag ist dort eine Warnung.
- Linux: „Im Dateimanager öffnen“ zeigt die Snapshots per `restic mount` als Ordner (braucht FUSE). Die Ansicht bleibt offen, bis „Ordneransicht schließen“ gewählt oder die App beendet wird.
- Backup: Der Fortschritt zeigt das Tempo (MB/s) und, wenn restic vorab zählt, die geschätzte Restzeit.
- Einstellungen → Ausschlüsse: Ein Hinweis zeigt zu breite Muster aus früheren „Übliche Ausschlüsse“ an und ersetzt sie auf Wunsch durch genauere.

### Geändert
- Snapshots anzeigen, durchsuchen, vergleichen und die Repository-Größe ermitteln legen keine Sperre mehr im Repository an (`--no-lock`). Das ist über SMB schneller und funktioniert auch, während ein anderer Rechner aufräumt.
- Repository: `.gitattributes` legt LF als Zeilenende fest, auch beim Auschecken unter Windows.
- „Übliche Ausschlüsse“ sind genauer: kein pauschales `**/target` mehr (Rust-Build-Ordner erkennt schon CACHEDIR.TAG, eigene Ordner dieses Namens fielen sonst aus dem Backup), von `.gradle` nur noch die Caches (`gradle.properties` bleibt gesichert) und von `AppData/Local/Packages` nur Cache und Temp der Store-Apps statt ihrer Daten.
- Windows: Ausschlüsse beachten keine Groß-/Kleinschreibung mehr (`--iexclude`), wie das Dateisystem selbst.
- Arch-Paket und Windows-Setup liefern den Lizenztext mit.
- CI: Unter Windows wird der Zeitplan-Task wirklich in der Aufgabenplanung registriert und geprüft, unter Linux prüft `systemd-analyze verify` die erzeugten Units.

### Behoben
- Unter Windows konnte ein Dateifehler („another process has locked a portion of the file“) als gesperrtes Repository gemeldet werden; die App verwies dann fälschlich auf „Sperren entfernen“.
- Linux: Lag die Programmdatei in einem Pfad mit `$`, startete der Zeitplan nie (systemd ersetzt im Programmpfad keine Variablen, `$$` blieb wörtlich stehen).

## [0.4.4]

### Neu
- Helles und dunkles Design. Die App folgt dem System; unter „Info“ lässt sich „Hell“ oder „Dunkel“ fest wählen.
- Einstellungen: Ein Hinweis zeigt nicht gespeicherte Änderungen an, „Verwerfen“ stellt den gespeicherten Stand wieder her.
- Snapshots: Der Pfad über der Dateiliste ist anklickbar und führt direkt in übergeordnete Ordner.

### Geändert
- Die Oberfläche ist ruhiger gestaltet: Abschnitte mit Überschrift statt Karten, neutrale Farben, Text statt Symbolen.
- Backup: Letzter Lauf, nächster Termin und der Grund eines Fehlschlags stehen oben. Das Protokoll ist eingeklappt und öffnet sich bei einem Lauf, einer Warnung oder einem Fehler.
- Snapshots: Ein Klick irgendwo in die Zeile wählt den Snapshot (bisher nur auf die ID). Ziel und Optionen der Wiederherstellung stehen bei den Dateien; fehlt der Zielordner, fragt die App danach. „Repository prüfen“ und „Sperren entfernen“ liegen unter „Wartung“, das Entfernen aller Sperren fragt vorher nach.
- Einstellungen: Seltene Optionen stehen unter „Erweitert“.
- Zeitplan: Zustand und nächster Termin stehen oben, die Diagnose ist eingeklappt und öffnet sich bei Problemen.
- Info: Design, Erfolgsmeldung und Update-Suche werden sofort gespeichert.

### Behoben
- Snapshots: Der Vergleich mit einem anderen Snapshot lag unterhalb des Fensters und war nicht erreichbar.
- Backup: In kleinen Fenstern ließ sich der untere Teil nicht erreichen, und nach einem Backup erschien dessen Fortschritt auch bei anderen Aufgaben.
- Laufende Schritte („Suche …“) erschienen grün wie ein Erfolg.

## [0.4.3]

### Behoben
- War die Einstellungsdatei nicht lesbar (z. B. beschädigt), startete die App ohne Hinweis mit Standardwerten, konnte den eingerichteten Zeitplan damit ersetzen und überschrieb die Datei beim Speichern. Jetzt zeigt sie den Fehler an, lässt den Zeitplan in Ruhe und hebt die defekte Datei beim Speichern als `config.toml.defekt` auf. Geplante Läufe melden den Fehler im Zeitplan-Protokoll und als Desktop-Meldung (höchstens einmal täglich), statt still auszufallen.
- Sichern mehrere Rechner in dasselbe Repository, endete ein Lauf mit einer Warnung oder einem Fehler, wenn ein anderer Rechner es gerade sperrte. Backup, Aufräumen und Prüfung warten jetzt bis zu 5 Minuten auf die Sperre (restic ab 0.16).
- Linux: Die Datei `smb.cred` mit dem SMB-Passwort im Klartext blieb nach dem Einbinden liegen. Die App löscht sie jetzt direkt danach.
- Einstellungen und Zustandsdateien werden vor dem Umbenennen auf die Platte geschrieben; nach einem Stromausfall bleibt keine leere Datei zurück.
- Ließ sich ein Ordner im Snapshot nicht laden, standen unter dem neuen Pfad noch die Dateien des vorigen Ordners.

### Geändert
- Snapshots durchsuchen: Schon geöffnete Ordner erscheinen sofort, ohne restic erneut zu starten. Ordner mit sehr vielen Dateien lassen sich flüssig scrollen, lange Namen werden gekürzt (voller Name beim Überfahren).
- Die Repository-Karte lädt schneller (ein restic-Aufruf weniger).
- Abhängigkeiten aktualisiert, darunter `serde_json` und `url` mit bekannten Sicherheitslücken.
- Intern: Der Workflow `audit` prüft die Abhängigkeiten wöchentlich auf bekannte Lücken. Das mitgelieferte `restic.exe` und die AppImage-Werkzeuge haben eine feste Version und werden per Prüfsumme geprüft.

## [0.4.2]

### Behoben
- Windows: Ließ sich die Freigabe mit `net use` nicht über die Eingabe verbinden, übergab die App das SMB-Passwort als Argument; es war dann kurz in der Prozessliste sichtbar. Dieser Rückfall läuft jetzt direkt über die Windows-API (`WNetAddConnection2W`), ohne das Passwort in einer Befehlszeile.
- Aufräumen alter Snapshots (`forget --prune`), die regelmäßige Teilprüfung und das Laden der Repository-Größe ließen sich nicht abbrechen. „Abbrechen“ und das Beenden der App wirkten erst, wenn restic damit fertig war; bis dahin blieb auch die Freigabe eingebunden. Ein Abbruch beim Aufräumen oder Prüfen beendet jetzt nur diese Schritte; das Backup selbst ist dann schon gesichert und zählt als „mit Warnungen“.
- Zeitplan-Läufe: Unter „Frühere Läufe“ und in `last-run.log` stand nur „Backup abgeschlossen.“, ohne neue Dateien und hinzugefügte Datenmenge. Jetzt steht dort dieselbe Zusammenfassung wie bei einem Backup aus dem Fenster.

### Geändert
- Ein gesperrtes Repository erkennt die App bei restic ab 0.17 am Exit-Code statt am Wortlaut der Meldung; der Hinweis auf „Sperren entfernen“ erscheint damit zuverlässiger.
- Weniger Last während eines Laufs: Fortschritt und Meldungen zeichnen das Fenster nur bei Bedarf neu (statt viermal pro Sekunde), restic meldet seinen Fortschritt seltener, und `restic version` wird nur noch einmal je Programmstart abgefragt.
- Ein Backup aus dem Fenster endet im Protokoll wie ein Zeitplan-Lauf mit „Backup abgeschlossen.“ (bisher „Backup erfolgreich.“).
- Intern: Der Zustand des Fensters ist nach Tabs gegliedert (`SettingsForm`, `SnapshotView`, `ScheduleDiag`), statt rund 60 Felder in einer Ebene.
- Intern: Die CI prüft den Code mit Clippy (Warnungen gelten als Fehler, unter Linux und Windows); die bisherigen Warnungen sind behoben.
- Intern: Die Workflows belegen weniger Actions-Speicher. Pakete aus Pull Requests bleiben nur noch 3 Tage, ein erfolgreicher main-Build löscht die Pakete älterer main-Builds, der Release-Workflow löscht die Artefakte nach dem Veröffentlichen (die Pakete liegen dann am Release), und den Rust-Cache legt nur noch main an.

## [0.4.1]

### Behoben
- Linux mit Wayland (z. B. KDE Plasma): Das X des Fensters schickte die App nicht in den Hintergrund, das Fenster blieb einfach offen. Wayland kann ein Fenster nicht verstecken; die App läuft dort jetzt über XWayland, wo das geht. Ohne XWayland wird das Fenster stattdessen minimiert.

### Neu
- Linux: Das Einbinden der Freigabe fragt nicht mehr jedes Mal nach dem Benutzer-Passwort. Beim ersten Einbinden aus dem Fenster (oder über „Zeitplan aktivieren“ bzw. „Jetzt einrichten“ im Zeitplan-Tab) trägt die App die Freigabe einmalig in `/etc/fstab` ein (`user,noauto`); dafür wird ein einziges Mal nach dem Passwort gefragt. Danach bindet sie ohne Rückfrage ein, auch im Zeitplan. Die bisherige Datei bleibt als `/etc/fstab.restic-backup-app.bak` erhalten; ändern sich NAS, Freigabe oder SMB-Benutzer, wird die Zeile ersetzt.
- Seitenleiste: Schaltfläche „Beenden“ beendet das Programm ganz (auch ohne Tray-Icon).

### Geändert
- Das X des Fensters schickt die App immer in den Hintergrund. Die Option dazu im Info-Tab entfällt.
- Linux, Zeitplan-Tab: Die Karte „Automatisches Einbinden“ zeigt, ob das Einbinden eingerichtet ist. Die Schaltfläche „Credentials-Datei anlegen“ entfällt, die Datei schreibt die App bei jedem Einbinden selbst.

## [0.3.29]

### Behoben
- Ältere restic-Versionen (vor 0.15, z. B. 0.14 aus Debian 12): Das Backup scheiterte mit „unknown flag“, weil `--read-concurrency` und `--no-scan` immer übergeben wurden. Beide Schalter werden jetzt nur noch gesetzt, wenn die installierte restic-Version sie kennt.
- Unter „Frühere Läufe“ stand bei einem abgebrochenen Backup „Fehler“ statt „Abgebrochen“.
- Verlauf, Protokoll des letzten Laufs und Ergebnis der Repository-Prüfung werden wie die übrigen Zustandsdateien erst vollständig geschrieben und dann umbenannt. Ein Absturz oder Stromausfall mitten im Schreiben hinterlässt keine halbe Datei mehr.

### Neu
- Wiederherstellung, „Repository prüfen“ und die Dateisuche lassen sich abbrechen (Snapshots-Tab, „Abbrechen“ neben der Statusmeldung). Die Wiederherstellung zeigt mit restic ab 0.17 einen Fortschrittsbalken.
- Wiederherstellen am Originalort (Snapshots-Tab, „Am Originalort wiederherstellen“): schreibt eine Datei, einen Ordner oder den ganzen Snapshot dorthin zurück, wo gesichert wurde. Vor dem Start wird nachgefragt. Braucht restic 0.17 oder neuer; unter Windows nur für Pfade mit Laufwerksbuchstaben.
- Wiederherstellung: Auswahl, was mit vorhandenen Dateien geschieht (überschreiben, nur geänderte ersetzen, nicht anfassen; wirkt ab restic 0.17), und Option „Danach prüfen“ (`restic restore --verify`).
- Warnung bei wenig freiem Platz auf dem NAS: Nach dem Backup wird der freie Platz gemessen; liegt er unter der Schwelle (Einstellungen → Repository, Standard 20 GB, 0 = aus), endet der Lauf mit einer Warnung samt Desktop-Meldung. Die Repository-Karte hebt den Wert dann hervor.
- Windows: Die Repository-Karte zeigt jetzt auch den freien Platz auf dem NAS (bisher nur unter Linux).

### Geändert
- „Zeitplan aktivieren“ und „Zeitplan entfernen“ laufen im Hintergrund; das Fenster friert dabei nicht mehr kurz ein.
- Kleinere Programmdatei und etwas schnellerer Start (Release-Build mit Thin-LTO und ohne Debug-Symbole).
- Die Snapshot-Liste filtert einmal je Bild statt zweimal je Snapshot (flüssiger bei vielen Snapshots).
- Intern: Die Oberfläche ist je Tab in ein eigenes Modul aufgeteilt (`src/app/`), die Wiederherstellungs-Logik liegt in `src/restore.rs`, der Build-Workflow hat nur noch Leserechte.

## [0.3.28]

### Behoben
- Zeitplan: Nach einem Fehlschlag wartete er pauschal zwei Stunden, auch bei einer kurzen Störung direkt nach dem Aufwachen („Netzwerkname wurde nicht gefunden“). War der Rechner danach nur kurz an, gab es kein Backup. Jetzt wird gestaffelt wiederholt: nach 5 Minuten, dann nach 15 Minuten, einer Stunde und danach alle zwei Stunden.
- Ein abgebrochenes Backup (Fenster oder Zeitplan-Lauf) zählt nicht mehr als Fehlschlag: keine Fehlermeldung, keine Wartezeit, im Verlauf und unter „Letzter Lauf“ steht „Abgebrochen“. Auch ein Fehler bei einem von Hand gestarteten Backup bremst den Zeitplan nicht mehr.
- Windows: Die Bedingung „nur bei Netzwerk“ am Task ist entfernt. Stand das WLAN bei Anmeldung oder Entsperren noch nicht, verfiel der Start, und der nächste Versuch kam erst bis zu 30 Minuten später. Ob das NAS erreichbar ist, prüft das Programm ohnehin selbst.
- Windows: „Zeitplan aktivieren“ ersetzt den Task, statt ihn vorher zu löschen. Scheiterte das Anlegen, blieb bisher gar kein Zeitplan übrig.
- Linux: „Zeitplan entfernen“ löscht auch die Timer- und Dienst-Datei. Vorher blieb sie liegen, und eine Programm-Aktualisierung (oder ein umbenanntes AppImage) schaltete den entfernten Zeitplan wieder ein.
- Linux: Eine Freigabe, die noch eingebunden ist, aber nicht mehr antwortet (nach Standby oder Netzwechsel), wird erkannt, getrennt und neu eingebunden. Vorher lief restic auf den toten Mount und der Lauf scheiterte.
- Linux: Nach „Zeitplan aktivieren“ wird der Timer neu gestartet, damit geänderte Uhrzeiten sicher gelten. Wurde die Programmdatei im laufenden Betrieb ersetzt, trägt der Zeitplan nicht mehr den Pfad mit „ (deleted)“ ein.
- Die Meldung „Backup überfällig“ kam nur, wenn das NAS nicht erreichbar war. Jetzt auch bei wiederholten Fehlschlägen, wenn noch nie ein Backup gelang (gezählt ab dem Einrichten des Zeitplans) und wenn der Zeitplan gar nicht startet: Die App prüft das im Hintergrund selbst alle 10 Minuten. Weiterhin höchstens einmal täglich und nicht während einer Pause.

### Geändert
- Der Zeitplan startet das Programm alle 10 statt alle 30 Minuten. Windows zusätzlich beim Aufwachen aus dem Standby, sobald ein Netzwerk verbunden ist, und ein zweites Mal 2 Minuten nach der Anmeldung. Ein verpasstes Backup wird so deutlich schneller nachgeholt.
- Schlägt ein Zeitplan-Lauf fehl, erscheint die Desktop-Meldung erst beim zweiten Fehlschlag in Folge (der erste wird nach 5 Minuten wiederholt). Im Verlauf steht er sofort.
- Windows: Ein Zeitplan-Lauf darf 72 statt 12 Stunden dauern (großes erstes Backup). Die Trigger nennen den Benutzer mit Domäne.
- Wird die App aus einem Entwicklungs-Build (Cargo-Ordner `debug` oder `release`) gestartet, biegt sie den Zeitplan nicht mehr auf diese Datei um, solange die eingetragene Programmdatei existiert.
- Bestehende Zeitpläne werden beim nächsten Start der App automatisch auf die neuen Trigger umgestellt.

### Neu
- Zeitplan-Tab, Karte „Diagnose“: Zustand des Tasks bzw. Timers im System, eingetragene Programmdatei (mit Warnung, falls sie fehlt), letzter Start mit Ergebnis, letztes Backup, nächster Termin, Fehlversuche mit Zeitpunkt des nächsten Versuchs und unter Linux ein Hinweis auf den fehlenden fstab-Eintrag. „Zeitplan prüfen“ zeigt, was ein Zeitplan-Lauf jetzt täte, ohne ein Backup zu starten.
- Zeitplan-Protokoll (`schedule.log` im Datenverzeichnis): Jede Entscheidung des Zeitplans steht dort mit Uhrzeit („Kein Backup fällig“, „NAS nicht erreichbar“, „pausiert“, „Backup gestartet“ …). Die letzten Einträge zeigt die Karte „Diagnose“. Unter Windows war bisher nicht nachvollziehbar, warum ein Lauf nichts tat.
- Windows: Option „Rechner zu den Uhrzeiten aus dem Standby wecken“ (Zeitplan → Laptop und Pause, Standard aus).
- Linux: „Zeitplan aktivieren“ warnt, wenn der fstab-Eintrag fehlt, den geplante Läufe zum Einbinden brauchen.

## [0.3.27]

### Behoben
- Schlüsselbund: War er beim ersten Zugriff noch nicht bereit (kurz nach Anmeldung oder Aufwachen, „No default store has been set“), blieb er für den ganzen Prozess unbrauchbar, im Fenster also bis zum Neustart der App. Jetzt versucht jeder Zugriff die Verbindung erneut, und der Zeitplan-Lauf wartet bis zu 4 Minuten auf ihn (statt sich wie in 0.3.26 selbst neu zu starten). Gespeicherte Passwörter bleiben gültig.
- Die Erkennung eines Zeitplan-Laufs fasst die Backup-Sperre nur noch an, wenn ein Lauf seinen Status gemeldet hat. Vorher hielt die App sie alle paar Sekunden kurz zur Probe; ein Zeitplan-Lauf, der genau dann startete, hätte sich mit „läuft bereits“ beendet.
- Startet man ein Backup, während gerade ein Zeitplan-Lauf begonnen hat, zeigt die App diesen Lauf an statt des Fehlers „Es läuft bereits ein Backup“.

### Geändert
- „Abbrechen“ bei einem Zeitplan-Lauf meldet „Abbruch angefordert“ und lässt sich nicht mehrfach drücken.

## [0.3.26]

### Behoben
- Ein Backup, das der Zeitplan gestartet hat, erkennt die App jetzt: Auf dem Tab „Backup“ erscheint „Zeitplan-Backup läuft“ mit Schritt und Fortschritt, „Backup jetzt starten“ ist solange gesperrt (statt „Es läuft bereits ein Backup“ als Fehler). Nach dem Ende laden Letzter Lauf, Verlauf und Snapshots sich neu. Funktioniert unter Linux und Windows (Dateisperre und Statusdatei im Datenverzeichnis).
- „Abbrechen“ stoppt auch ein Zeitplan-Lauf (über die Datei `cancel.flag`, ohne Signale).
- Linux: Ist der Schlüsselbund kurz nach Anmeldung oder Aufwachen noch nicht bereit („No default store has been set“), startet sich der Zeitplan-Lauf bis zu 8× im Abstand von 30 s neu, statt sofort mit Fehler zu enden.

## [0.3.25]

### Geändert
- „Übliche Ausschlüsse“ (Windows) enthalten `ntuser.dat*` und `usrclass.dat*` auch klein geschrieben. restic unterscheidet Groß- und Kleinschreibung, und die gesperrten Registry-Dateien `ntuser.dat.LOG1`/`LOG2` lösten bei jedem Lauf die Warnung „Einige Dateien waren nicht lesbar“ aus. Bestehende Einstellungen ändern sich nicht: „Übliche Ausschlüsse“ einmal erneut anklicken oder `**/ntuser.dat*` eintragen.

## [0.3.23]

### Geändert
- Linux: Das X des Fensters schickt die App auch ohne Tray-Icon in den Hintergrund (wie unter Windows). Ein erneuter Programmstart holt das Fenster zurück; „Beenden“ in der Seitenleiste beendet die App ganz. Die Option heißt jetzt „Fenster schließen (X) = im Hintergrund weiterlaufen“ und ist immer sichtbar.

## [0.3.23]

### Geändert
- Die Schaltfläche „Beenden“ in der Seitenleiste ist entfernt (sie zeigte unter Windows außerdem ein leeres Kästchen). Beenden geht über das X des Fensters (Option „Fenster schließen = in den Tray“ aus) oder über das Tray-Menü.
- Vor dem Aufräumen entfernt die App veraltete Repository-Sperren (`restic unlock`). Eine nach einem abgebrochenen Lauf liegengebliebene Sperre löste sonst bei jedem Lauf die Warnung „Aufräumen fehlgeschlagen“ aus.
- „Übliche Ausschlüsse“ enthalten jetzt Sperrdateien laufender Programme (`LOCK` der Browser-Datenbanken, `.codex`-Sperrdateien). Unter Windows sind sie nicht lesbar und lösten bei jedem Lauf die Warnung „Einige Dateien waren nicht lesbar“ aus. Bestehende Einstellungen ändern sich nicht: den Button „Übliche Ausschlüsse“ einmal erneut anklicken.

## [0.3.22]

### Hinzugefügt
- Seitenleiste: Schaltfläche „Beenden“ beendet das Programm ganz. Bisher ließ es sich mit Tray nur über das Tray-Menü beenden, das unter manchen Linux-Desktops (z. B. KDE/Wayland) fehlt oder nicht reagiert.
- Neue Option „Fenster schließen = in den Tray minimieren“ (Info-Tab, nur mit Tray, Standard an). Ist sie aus, beendet das Schließen des Fensters die App.

### Behoben
- „Beenden“ im Tray-Menü beendet den Prozess jetzt auch dann, wenn das versteckte Fenster den Schließen-Befehl nicht verarbeitet (nach 10 s wird er beendet).

## [0.3.21]

### Geändert
- Linux: Der Zeitplan startet das Backup mit niedriger CPU- und Platten-Priorität (`Nice=10`, `IOSchedulingClass=idle`), der Rechner bleibt flüssig.
- Abbrechen eines Backups beendet restic unter Linux zuerst sauber (SIGINT) und erst nach 15 s hart. So bleibt keine Repository-Sperre liegen, die später das Aufräumen blockiert.
- Das Protokoll gibt bei „permission denied“ einen Tipp (Rechte korrigieren oder Pfad ausschließen).

### Behoben
- Linux: Die fstab-Zeile maskiert Leerzeichen und Sonderzeichen in Pfaden und Freigabenamen (`\040`), und die Erkennung eines eingehängten Mountpunkts versteht Tab, Zeilenumbruch und Backslash. Vorher funktionierte der automatische Mount bei solchen Pfaden nicht.
- Linux: Pfade mit `%` oder `$` im systemd-Dienst werden maskiert, sonst startete der Zeitplan nicht.
- Linux: Der Rechnername wird aus `/proc/sys/kernel/hostname` gelesen. Fehlt das Programm `hostname` (z. B. Arch), wurde das Aufräumen bei jedem Lauf übersprungen und als Warnung gemeldet.

## [0.3.20]

### Behoben
- Windows-Installer: Läuft noch eine `restic.exe` aus dem Installationsordner (z. B. ein Backup, dessen App beendet wurde), beendet der Installer sie jetzt mit. Vorher brach das Update mit „DeleteFile schlug fehl; Code 5. Zugriff verweigert“ ab. Andere restic-Programme des Benutzers bleiben unberührt.

## [0.3.19]

### Geändert
- Die App lässt sich nicht mehr zweimal öffnen (Windows und Linux). Ein zweiter Start holt das laufende Fenster nach vorn, auch aus dem Tray, und beendet sich. Der Start beim Anmelden (`--autostart`) und der Zeitplan sind davon nicht betroffen.

### Behoben
- Linux: Das Fenster-Icon (Titelleiste, Taskleiste, Alt-Tab) fehlte, weil das Fenster keine feste Kennung hatte und das System es nicht der `.desktop`-Datei zuordnen konnte. Das Fenster meldet sich jetzt als `restic-backup-app` (`app_id`, `StartupWMClass`).
- Das Protokoll nennt jetzt, welche Dateien bei einer Warnung nicht gesichert werden konnten („Nicht lesbar: …“, die ersten 10 je Ordner). Bisher stand dort nur „Backup mit Warnungen“.
- Windows: Desktop-Meldungen erscheinen als „restic Backup“ statt als „Windows PowerShell“.

## [0.3.18]

### Hinzugefügt
- Snapshots-Tab: Dateisuche im gewählten Snapshot (`restic find`, ohne Beachtung der Groß-/Kleinschreibung, `*` und `?` möglich). Treffer lassen sich einzeln wiederherstellen oder (Ordner) in der Ordneransicht öffnen.
- Neue Option „Auch nach erfolgreichem Backup eine Desktop-Meldung senden“ (Info-Tab, Standard aus). Warnungen und Fehler werden weiterhin immer gemeldet.

### Geändert
- Linux: Neue Option „Nicht in andere Laufwerke und Netzfreigaben wechseln“ (`--one-file-system`, Standard an). Eingehängte Laufwerke, USB-Platten und Netzfreigaben unterhalb eines gewählten Ordners werden nicht mehr mitgesichert, nur die gewählten Ordner selbst.
- Die Oberfläche zeichnet nur noch alle 250 ms neu, solange etwas läuft, statt bei jedem Frame (weniger CPU- und GPU-Last).
- Grafik über OpenGL (glow) statt wgpu/Vulkan: schnellerer Start, weniger Speicher. Die Oberfläche braucht kein Vulkan.

### Behoben
- Das Datenverzeichnis der App (NAS-Mountpunkt mit dem Repository, restic-Cache, SMB-Zugangsdaten) wird immer vom Backup ausgeschlossen. Unter Linux liegt der Mountpunkt unter `~/.local/share`, ein gewähltes Home-Verzeichnis hätte also das Repository in sich selbst gesichert.
- Während eines Laufs drehten sich bis zu drei Spinner gleichzeitig. Es bleibt eine Anzeige „Arbeitet …“ in der Seitenleiste.

## [0.3.17]

### Hinzugefügt
- Snapshots-Tab: „Sperren entfernen“ führt `restic unlock` aus (nur veraltete Sperren). Mit „auch aktive“ werden alle Sperren entfernt (`--remove-all`). Läuft auf diesem Rechner gerade ein Backup, wird nichts entfernt.
- Einstellungen: Feld „Rechnername“ für Snapshots. Ein fester Name verhindert, dass nach einer Umbenennung des Rechners das ganze Backup neu eingelesen wird (kein Parent-Snapshot) und das Aufräumen alte Snapshots übersieht. Leer = Name des Rechners wie bisher.

### Geändert
- Neue Einstellung „Schneller sichern“ (Standard an): restic zählt die Dateien nicht mehr vorab (`--no-scan`), das Backup beginnt sofort. Dafür zeigt die Fortschrittsanzeige Dateien und Datenmenge statt Prozent.
- Backups auf das NAS sind schneller: größere Packdateien (`--pack-size 64`, weniger SMB-Roundtrips) und mehr parallele Schreibvorgänge im Repository (`-o local.connections=8`, ab restic 0.17). Die App prüft die restic-Version und nutzt nur, was sie kennt; ältere Versionen laufen unverändert.
- Linux-Build: linuxdeploy und die AppImage-Runtime werden mit Wiederholungen geladen (GitHub lieferte gelegentlich HTTP 504).

### Behoben
- Ein GUI-Backup, das wegen eines bereits laufenden Backups nicht startete, zählte als Fehlschlag und hielt den Zeitplan 2 Stunden zurück.
- Liegt der letzte Erfolg in der Zukunft (Uhr zurückgestellt, Zeitzonenwechsel), blockiert das den Zeitplan nicht mehr.
- Ein hängengebliebenes Repo-Lock führt im Protokoll zu einem Hinweis auf „Sperren entfernen“.
- Zeitstempel der Repository-Prüfung und des Aufräumens werden atomar geschrieben.

## [0.3.16]

### Geändert
- „Übliche Ausschlüsse“ unterscheidet jetzt zwischen Windows und Linux und wählt automatisch die Muster für das System, auf dem die App läuft (plus allgemeine Muster wie `node_modules`). Der Button zeigt das System an, z. B. „Übliche Ausschlüsse (Windows)“.

## [0.3.15]

### Geändert
- Windows: Die App setzt `DISABLE_RTSS_LAYER=1` für sich selbst. Dadurch lädt RTSS seinen Vulkan-Layer nicht mehr in die App, und das FPS-Overlay von MSI Afterburner wird nicht mehr eingeblendet.

## [0.3.14]

### Geändert
- Windows-Installer: Eine laufende Instanz der App (Fenster, Tray oder Zeitplan-Lauf) wird vor dem Update bzw. der Deinstallation automatisch beendet.
- „Übliche Ausschlüsse“ ist deutlich erweitert (Windows und Linux): weitere Browser-, Electron-, GPU- und Shader-Caches (NVIDIA, Brave, Edge, Chrome, Firefox, Discord, VS Code), Windows-Update- und WebCache-Ordner, `AppData\Local\Programs`, Paket-Caches (pip, NuGet, Maven, rustup), Spiele-Daten (Fortnite, Steam) sowie unter Linux Flatpak, Container, Steam und Systemordner wie `/proc` und `/tmp`. So wird weniger Unnötiges gesichert, und das Backup dauert kürzer.

## [0.3.13]

### Behoben
- Windows: Die SMB-Verbindung scheiterte seit 0.3.11 mit „Systemfehler 67 – Der Netzwerkname wurde nicht gefunden“, weil dem UNC-Pfad ein führender Backslash fehlte (nur einer statt zwei vor dem Servernamen).

### Geändert
- Der Fortschrittsbalken ist nicht mehr animiert und zeichnet das Fenster dadurch nicht mehr dauernd neu (weniger GPU-Last).

## [0.3.12]

### Geändert
- Backups laufen deutlich schneller: Das Aufräumen alter Snapshots (`forget`) läuft weiter bei jedem Lauf, das langsame `--prune` (liest über SMB den ganzen Index) aber nur noch alle 7 Tage und mit `--max-unused 10%`.
- Die Teilprüfung (`restic check`) nutzt jetzt den lokalen Cache und muss die Metadaten nicht mehr jedes Mal neu über SMB laden.
- restic nutzt einen festen Cache im Datenverzeichnis (`restic-cache`), den GUI und Zeitplan gemeinsam verwenden.
- Das Backup liest mit `--read-concurrency 4` mehr Dateien parallel ein.
- Neue Einstellungen starten mit „Cache-Ordner ausschließen“ (`--exclude-caches`) aktiv.

### Behoben
- Ist der Rechnername unbekannt, wird das Aufräumen übersprungen statt die Snapshots anderer Rechner im Repo auszudünnen.

## [0.3.11]

### Geändert
- Windows: Besteht schon eine Anmeldung mit einem anderen Benutzer am selben NAS (z. B. Netzlaufwerke), verbindet die App die Backup-Freigabe unter einem zweiten Servernamen (Reverse-DNS-Name bzw. IP), den Windows als eigenen Server behandelt. Netzlaufwerke mit anderen Benutzern und das Backup stören sich so nicht mehr.

## [0.3.10]

### Behoben
- Der Zeitplan wird beim Start der App automatisch erneuert, wenn er mit einer älteren Programmversion angelegt wurde (vorher lief nach einem Update der alte Task mit `--run-backup` und nur den Uhrzeit-Triggern weiter, bis man „Zeitplan aktivieren“ erneut drückte).
- Windows: Ein „getrennter“ Netzwerk-Eintrag mit falschen Anmeldedaten wurde als verbunden gewertet, sodass erst restic nach rund 15 Minuten mit „Benutzername oder Kennwort falsch“ scheiterte. Jetzt gibt es einen echten Zugriffstest, veraltete Einträge werden ersetzt, und bei einer Anmeldung mit anderem Benutzer (Fehler 1219) kommt eine verständliche Meldung.
- Nach einem fehlgeschlagenen Zeitplan-Lauf wartet der Zeitplan zwei Stunden, statt alle 30 Minuten erneut zu sichern, zu melden und den Verlauf zu füllen.

## [0.3.9]

### Behoben
- Scheitert nach einem erfolgreichen Backup nur das Aufräumen alter Snapshots (z. B. Repo gesperrt), gilt der Lauf jetzt als Warnung statt als Fehler; vorher sicherte der Zeitplan deshalb alle 30 Minuten erneut.
- Backup konnte hängen bleiben, wenn restic eine Zeile mit ungültiger UTF-8-Kodierung ausgab.
- Ein Lauf ohne NAS-Adresse, Freigabe oder Quellordner endet mit einer klaren Meldung statt einer leeren Fehlermeldung.
- Einstellungen und Zustandsdateien (letzter Erfolg, Pause …) werden atomar geschrieben und bleiben bei Absturz oder Stromausfall heil.

### Geändert
- Release-Workflow vereinfacht: keine Eingaben mehr, die Version kommt aus der `Cargo.toml` von `main`; Changelog-Abschnitt und Commit-SHA sind nicht mehr nötig (`Cargo.lock` muss weiter zur Version passen).
- Release-Ablauf wie beim cctv-viewer: Die Version wird im Pull Request erhöht; der manuell gestartete Workflow `release` prüft Version, Changelog und den Build des Commits, veröffentlicht die dort gebauten Pakete unverändert (mit `SHA256SUMS.txt`) und ändert nichts an `main`. `build.yml` veröffentlicht nicht mehr selbst.

## [0.3.8]

### Neu
- Zeitplan für Laptops: Der Zeitplan startet das Programm jetzt zu den Uhrzeiten, bei der Anmeldung, beim Entsperren und alle 30 Minuten (Linux: Timer beim Start der Sitzung und alle 30 Minuten auf der Echtzeituhr, auch nach dem Aufwachen). Gesichert wird nur, wenn seit dem letzten geplanten Termin noch kein Backup gelang – kein doppeltes Sichern mehr nach langer Pause oder kurz nach einem manuellen Lauf.
- Ist das NAS nicht erreichbar (z. B. unterwegs), wird der Zeitplan-Lauf still übersprungen: kein Fehler, keine Meldung, `last-run.log` und Verlauf bleiben unverändert. Der nächste Trigger versucht es erneut.
- Meldung „Backup überfällig“, wenn seit einstellbar vielen Tagen (Standard 3, 0 = aus) kein Backup gelang; höchstens einmal täglich.
- Option „Nur am Netzteil sichern“ (Windows: Task-Einstellung, Linux: `ConditionACPower`). Windows startet den Task außerdem nur bei vorhandener Netzwerkverbindung.
- Zeitplan pausieren (bis morgen früh oder eine Woche) im Zeitplan-Tab und im Tray-Menü; Anzeige im Backup-Tab.
- Ein Backup läuft nie doppelt (GUI und Zeitplan sperren sich gegenseitig, die Sperre wird bei Absturz oder Stromausfall automatisch frei).
- Update-Suche: Info-Tab „Nach Updates suchen“; beim Start höchstens einmal täglich (abschaltbar). Es wird nur die öffentliche GitHub-Release-Seite abgefragt.

### Geändert
- Der Zeitplan startet `--scheduled` statt `--run-backup` (`--run-backup` sichert weiterhin immer). **Nach dem Update den Zeitplan einmal neu aktivieren.**
- Verbindungsversuche im Zeitplan-Lauf: 2 × 30 s statt 5 × 60 s, dafür vorher ein kurzer Erreichbarkeitstest.
- Windows: Zeitplan entfernen braucht nur noch einen PowerShell-Aufruf statt 25 `schtasks`-Prozessen.

## [0.3.7]

- Release 0.3.7

## [0.3.6]

- Release 0.3.6

## [0.3.5]

### Neu
- Lizenzdatei (MIT) hinzugefügt.
- Übersicht: Karte „Repository“ mit Größe, Snapshot-Anzahl und (unter Linux) freiem Platz auf dem NAS; die Daten werden per Knopfdruck geladen.
- Snapshots: Filter nach Ordner und Zeitraum (zusätzlich zum Textfilter) und Vergleich zweier Snapshots (`restic diff`).
- Einstellungen lassen sich exportieren und importieren (Info-Tab, ohne Passwörter).
- Regelmäßige Integritätsprüfung: Der Zeitplan-Lauf prüft alle 7 Tage 5 % der Repo-Daten (einstellbar, 0 = aus); ein Fehler zählt als Warnung. Die Übersicht zeigt das Datum der letzten Prüfung.
- Desktop-Benachrichtigung bei Warnung oder Fehler nach einem Lauf (auch bei Zeitplan-Läufen).
- Tray-Icon (Öffnen, Backup jetzt, Beenden): Fenster schließen legt es in den Tray. Ohne Tray-Dienst (z. B. GNOME ohne AppIndicator, unter Arch optional `libayatana-appindicator`) verhält sich die App wie bisher.

### Geändert
- Lange Hinweistexte sind unter „ⓘ Mehr“ aufklappbar; Einstellungen und Zeitplan sind gesperrt, solange ein Lauf aktiv ist.
- Release-Ablauf: Der Release-Workflow öffnet jetzt einen Release-PR statt direkt auf `main` zu pushen; `main` ist per PR und Pflichtprüfung „Anwendung prüfen“ geschützt.

### Behoben
- Übersicht: Doppelte Anzeigen entfernt – der aktuelle Schritt steht nur noch als Titel der Laufkarte (nicht zusätzlich als Zeile), und „Verlauf“ („Frühere Läufe“) wiederholt nicht mehr den Lauf aus „Letzter Lauf“.

## [0.3.4]

- Release 0.3.4

## [0.3.3]

### Neu
- Quellordner: Option „Jeden Ordner als eigenen Snapshot sichern“ (z. B. je ein Snapshot für `C:\Users\admin` und `C:\Users\xyz`). Die Aufbewahrung wird dann je Ordner angewendet; schlägt ein Ordner fehl, werden die übrigen trotzdem gesichert (Lauf gilt als Warnung). Beim Umstellen bleiben bereits vorhandene gemeinsame Snapshots bestehen und müssen bei Bedarf manuell gelöscht werden.

### Behoben
- Windows: Das Programmsymbol ist jetzt in der .exe eingebettet (vorher zeigten Explorer, Taskleiste und Verknüpfungen das Standard-Symbol).

## [0.3.2]

### Neu
- Ausschlüsse: Das Eingabefeld nimmt jetzt mehrere Muster auf einmal an (ein Muster pro Zeile einfügen, Leerzeilen und `#`-Kommentare werden ignoriert, Doppelte übersprungen).
- „Übliche Ausschlüsse“ deckt deutlich mehr ab: Temp-/Cache-Ordner, AppData (Temp, INetCache, Packages, Browser-Caches), `NTUSER.DAT*`, Windows-Systemdateien sowie Linux-Papierkorb und -Caches.

### Behoben
- Windows: Zeitplan aktivieren schlug bei mehreren Uhrzeiten fehl („New-ScheduledTaskTrigger … System.Object[]“); die Trigger werden jetzt korrekt geklammert.
- Backup: Meldet restic nach geschriebenem Snapshot einen Fehlercode (z. B. „Zugriff verweigert“ bei gesperrten Ordnern unter Windows), gilt der Lauf als Warnung statt als Fehler.

## [0.3.1]

### Neu
- Autostart: Option „Programm beim Anmelden automatisch starten (minimiert)“ im Tab Zeitplan (Linux: `~/.config/autostart`, Windows: Run-Schlüssel).
- Verpasste Backups werden nachgeholt, auch wenn der PC mehrere Tage aus war: Linux über `Persistent=true` im Timer, Windows über „StartWhenAvailable“ (Task jetzt per PowerShell mit einem Trigger je Uhrzeit angelegt).
- Zeitplan-Läufe versuchen die NAS-Verbindung bis zu 5-mal (je 60 s Abstand), falls das Netzwerk direkt nach dem Start noch fehlt.
- Backup-Tab zeigt das Alter des letzten Laufs und warnt ab 2 Tagen („Überfällig“).
- Arch Linux: `packaging/arch/PKGBUILD` und `install.sh` zum Installieren und Aktualisieren als pacman-Paket.

### Behoben
- Zeitplan bei AppImage: Der Timer startet jetzt die AppImage-Datei (`$APPIMAGE`) statt eines temporären Mount-Pfads, der nach dem Beenden verschwindet.
- GitHub-Workflows: Pull Requests wurden doppelt gebaut (Push + PR), Release-Commits und reine Doku-Änderungen lösen keinen unnötigen Build mehr; veraltete Läufe werden abgebrochen.

## [0.3.0]

### Neu
- Zeitplan: mehrere Uhrzeiten pro Tag (Schnellauswahl 1×/2× täglich, alle 6/3 Stunden, stündlich) und Wochentage wählbar. Linux: mehrere `OnCalendar`-Einträge im systemd-Timer; Windows: ein Task je Uhrzeit. Ältere Einzel-Uhrzeit wird übernommen.
- Lokaler Verlauf der letzten Läufe (`history.tsv` im Datenverzeichnis, max. 200 Einträge), im Backup-Tab sichtbar – auch für Läufe des Zeitplans.
- Neue Oberfläche: dunkles Theme mit Akzentfarbe, Seitenleiste, Karten-Layout, farbige Statusmeldungen.
- Backup-Tab: Status-Badge des letzten Laufs, Kennzahlen, Fortschrittskarte, farbiges Protokoll.
- Snapshots: automatisches Laden, Filterfeld, Tabelle mit lesbarer Zeit, Dateigrößen in KB/MB/GB, Link zum Zielordner nach Wiederherstellung.
- Einstellungen in Bereiche gegliedert, Speichern-Leiste bleibt unten sichtbar, Enter fügt Ausschlüsse hinzu.

### Behoben
- Das Protokoll des letzten Laufs wird nicht mehr bei jedem Frame von der Platte gelesen.

## [0.2.1]

### Behoben
- Windows-Setup lieferte nur einen Chocolatey-Shim statt der echten `restic.exe` mit; die App findet jetzt das mitgelieferte restic und fällt auf das restic aus dem PATH zurück, falls es nicht startet.

## [0.2.0]

### Neu
- Installer: Windows-Setup (Inno Setup, bringt restic mit), Linux `.deb` und AppImage; Release-Workflow bei Tag `v*`.
- Bestehende restic-Repos verwenden: Button „Repo prüfen“ (vorhanden / nicht vorhanden / Passwort falsch); ein neues Repo wird nur angelegt, wenn „Neues Repo anlegen“ aktiviert ist.
- Weitere Ausschlüsse: `--exclude-caches`, Markerdateien (`--exclude-if-present`, z. B. `.nobackup`), Größenlimit (`--exclude-larger-than`) und Vorlage „Übliche Ausschlüsse“.
- Button „Repository prüfen (check)“ im Snapshots-Tab.
- Protokoll des letzten Laufs (`last-run.log`), auch für den Zeitplan; Anzeige im Backup-Tab.
- Warnung im Log, wenn restic Dateien nicht lesen konnte (Exit-Code 3).
- Versionsanzeige in Fenstertitel und Tab-Leiste, App-Icon.
- Eingabeprüfung (Uhrzeit, Aufbewahrungsregeln) vor Speichern und Backup.

### Behoben
- Repo-Zustand wird unterschieden (nicht vorhanden / falsches Passwort / Fehler) statt jeden Fehler als „kein Repo“ zu werten.
- `forget` räumt nur noch Snapshots des eigenen Rechners auf (wichtig bei geteilten Repos).
- Keine parallelen restic-Aufrufe mehr in der GUI.
- Freigabe wird beim Beenden nur getrennt, wenn die App sie selbst verbunden hat; laufende Jobs werden vorher abgebrochen.
- Windows: SMB-Passwort wird nicht mehr als Kommandozeilenargument übergeben (Fallback vorhanden); Fehler 1219 wird korrekt erkannt; kein Konsolenfenster beim Zeitplan-Lauf.
- Linux: doppelten Credentials-Code entfernt.

## [0.1.0]
- Erste Version: restic-Backup-App (egui) mit SMB-Mount, Zeitplan, Restore und Retention.
