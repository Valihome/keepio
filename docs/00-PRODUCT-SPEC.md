# Keepio — Specificație de Produs Comercial (v2.1)

## 1. Viziune și Obiectiv
**Keepio** este un utilitar cross-platform (Desktop & NAS/Docker), 100% local-first, dedicat identificării și curățării în siguranță a dublurilor de **poze, clipuri video, muzică și fișiere exacte**.

Produsul elimină neajunsurile majore ale soluțiilor gratuite existente (precum Czkawka sau DupeGuru): blocarea NAS-ului în timpul scanării, interfețele greoaie în browser, lipsa regulilor inteligente de păstrare a originalului și riscul de ștergere accidentală.

---

## 2. Public Țintă și Strategie de Poziționare
Keepio **nu concurează** cu Apple Photos sau Google Photos pentru utilizatorul casual de telefon.

**Nișa principală:**
* **Utilizatori de NAS & Homelab** (Synology, QNAP, TrueNAS, Unraid, CasaOS) care migrează din cloud către stocare locală și au arhive media de ordinul TB-ilor.
* **Prosumeri & Fotografi amatori** cu arhive locale pe Windows/macOS și HDD-uri externe, care au nevoie de reguli clare (RAW+JPEG, EXIF Merge, Blur Detection) și garanția că nu pierd amintiri.

**Strategia de validare (Risc Minim):**
1. Construire și testare intensivă a MVP-ului pe arhive reale de pe NAS.
2. Validarea stabilității (Zero-Freeze, Zero-Crash) pe zeci de mii de fișiere.
3. Împachetare comercială (Ediția Desktop Tauri + Docker Multi-Arch, licențiere offline și site de prezentare).

---

## 3. Experiență de Utilizare (UI/UX) & Sistem de Ajutor

### A. Estetică Apple-Style
* **Design curat și aerisit:** Tipografie clară (sistem nativ `-apple-system`, `SF Pro` / `Inter`), spațiere generoasă, suprafețe discrete tip *frosted glass* (transluciditate subtilă pe sidebar/header), colțuri rotunjite consecvente și micro-tranziții fluide.
* **Fără aglomerație vizuală:** Opțiunile avansate stau în panouri curate, cu progres clar și feedback imediat.

### B. Sistem Extensibil de Teme
* **Default:** **Light**, **Dark** și **System** (detectare automată din OS/browser).
* **Extensibilitate:** Construit pe design tokens (variabile CSS semantice), permițând adăugarea rapidă de teme suplimentare de culoare (ex: *Graphite*, *Nord*, *Warm Paper*, *Ocean*) și accente personalizate fără rescrierea componentelor.

### C. Meniu Help Complet & Matrice de Combinații
Meniul **Help** din aplicație nu este un simplu FAQ, ci un **ghid operațional complet**:
* **Dicționar de câmpuri și funcții:** Fiecare buton, bifă, slider și regulă are explicație clară (*ce face*, *când să o folosești*, *impact pe viteză/siguranță*).
* **Scenarii și Combinații („Ce se întâmplă dacă...”):** Explică explicit efectul combinării setărilor (ex: `Silent` + `pHash` + `EXIF Merge` vs. `Turbo` + `Doar Exacte` vs. `Read-Only` + `Auto-Keep`).
* **Ajutor contextual:** Tooltip-uri discrete (`?`) lângă setările cheie + indicator live de estimare a impactului (*Viteză*, *Consum NAS*, *Nivel de Siguranță*).

---

## 4. Puncte Forte Comerciale (USP)
1. **Zero-Freeze (Auto-Throttling):** Adaptare automată la hardware (Desktop SSD vs. NAS HDD), cu priorități reduse de CPU/I/O.
2. **Siguranță Absolută:** Zero ștergere directă; mod Dry-Run, foldere Read-Only (Sursă de Adevăr), Carantină cu structură păstrată, **Zero Suprascriere** (`nume_1.ext`, `nume_2.ext`, `nume_3.ext` la orice coliziune) și Undo 1-Click.
3. **Motor Auto-Keep + EXIF Merge:** Alege automat originalul (rezoluție, metadate, bitrate, claritate) și copiază metadatele lipsă (GPS, dată) înainte de mutarea copiei.
4. **100% Local-First & Privacy-by-Design:** Zero cloud, zero telemetrie obligatorie, conformitate GDPR nativă.

---

## 5. Roadmap Funcțional (Pe Faze)

### Faza 1 — Nucleul Cross-Platform (MVP — 100% Sigur)
* Indexare incrementală în SQLite (`WAL`).
* Detectare duplicate exacte în 3 etape (Size -> Partial Hash -> SHA-256).
* Auto-Throttling (profiluri Silent / Balanced / Turbo) și excluderi automate per OS (`@eaDir`, `#recycle`, `.DS_Store`, `Thumbs.db`).
* Carantină atomică cu **Undo / Restore 1-Click** și mod **Dry-Run**.
* Foldere **Sursă de Adevăr (Read-Only Reference)** și **Profile / Jobs** salvate.
* Listă de excepții (**Ignore Pair**).
* Interfață Web **Apple-style** (paginată, **Keyboard-First Review**), **Teme Light/Dark/System** și **Meniu Help complet** cu matrice de combinații.
* Internaționalizare (i18n): Engleză și Română din start.

### Faza 2 — Diferențiatorul Pro (Media Inteligentă)
* **Poze:** Similaritate perceptuală (`pHash`/`dHash`), suport nativ `HEIC`/`AVIF`/`WebP`, vizualizare Side-by-Side cu zoom sincronizat.
* **EXIF Merge:** Copierea metadatelor lipsă (GPS, `DateTimeOriginal`) pe fișierul păstrat.
* **Cazuri foto avansate:** Gestionare perechi **RAW + JPEG**, **Live Photos / Motion Photos** și **Blur / Sharpness Detection** pentru rafale.
* **Video:** Extragere cadre cheie (`ffmpeg` LGPL) + comparare durată/rezoluție/bitrate.
* **Muzică:** Amprentă acustică (`Chromaprint` / `fpcalc`) + reguli lossless (`FLAC` peste `MP3`) și tag-uri ID3.
* **Teme suplimentare de culoare** în UI.

### Faza 3 — Automatizare, NAS Avansat & Lansare Comercială
* **Hardlinks / Reflinks (Copy-on-Write)** pe Btrfs, APFS și NTFS/ReFS ca alternativă la mutarea în carantină.
* **Bit-Rot Detection:** Detectarea coruperii silențioase pe disc folosind hash-urile SHA-256 deja stocate.
* **CLI complet** și **Notificări** (Webhook, Telegram, Discord, Email) + curățare foldere goale.
* **Export Diagnostic Anonim** (`.zip` cu loguri curățate de căi reale pentru suport).
* Licențiere offline (**Ed25519**), integrare Merchant of Record (Lemon Squeezy / Paddle), Code Signing și pipeline CI/CD.

---

## 6. Model de Monetizare și Compliance
* **Free:** Scanare completă (exacte + previzualizare similare), deduplicare nelimitată pentru fișiere 100% identice (SHA-256), Carantină și Undo.
* **Pro (Plată unică / licență pe viață cu 1 an de update-uri):** Deduplicare media (Poze, Video, Muzică), Auto-Keep avansat + EXIF Merge, RAW+JPEG/Live Photos, Hardlinks, Scanare programată și Ediția NAS/Docker.
* **Compliance tehnic:** Utilizare strictă a dependențelor compatibile comercial (FFmpeg exclusiv build **LGPL**, Chromaprint LGPL/MIT). Certificate Code Signing pentru Windows SmartScreen și macOS Gatekeeper.

---

## 7. Analiza SWOT

| **Puncte Tari (Strengths)** | **Puncte Slabe (Weaknesses)** |
| :--- | :--- |
| • Rezolvă durerea reală de pe NAS (Zero-Freeze + UI Apple-style rapid).<br>• Siguranță reală (Zero `rm`, Carantină + Undo 1-Click, Dry-Run, Read-Only).<br>• Inteligență pe media (Auto-Keep, EXIF Merge, RAW+JPEG, Live Photos, Blur Detection).<br>• Meniu Help complet cu efectul combinațiilor de setări (reduce fricțiunea).<br>• Privacy-by-Design (100% local-first, licențiere offline Ed25519).<br>• Un singur nucleu compilat pentru Desktop (Tauri) și NAS (Docker Multi-Arch). | • Complexitate tehnică ridicată pe v2 (HEIC/RAW, FFmpeg LGPL, diferențe Btrfs/APFS/NTFS).<br>• Bariera de încredere pentru un produs nou care atinge arhive personale.<br>• Costuri anuale și mentenanță pentru Code Signing (Apple/Windows).<br>• Suport tehnic dificil pe configurații eterogene de NAS și permisiuni. |

| **Oportunități (Opportunities)** | **Amenințări (Threats)** |
| :--- | :--- |
| • Migrația masivă din cloud (iCloud/Google One) către NAS-uri personale.<br>• UX slab sau învechit la competiția gratuită (Czkawka, DupeGuru, rmlint).<br>• Preferința comunităților homelab/prosumer pentru plată unică (20–40 €).<br>• Sinergie directă cu ecosistemul self-hosted (Immich, Nextcloud, Paperless). | • Modulele integrate gratuite din Apple Photos, Google Photos, Synology și Immich.<br>• Risc reputațional major la orice bug care ar corupe fișierele unui client.<br>• Disponibilitate redusă de plată în segmentul general de utilitare.<br>• Formate media noi și restricții de securitate OS în evoluție. |
