# Keepio — Interfața Web Apple-Style, Sistemul de Teme & Meniul Help

Acest document descrie arhitectura interfeței web din `frontend/` (**React + TypeScript + Vite + Tailwind CSS v4**), sistemul extensibil de teme bazat pe CSS Design Tokens, internaționalizarea (`ro` / `en`), fluxurile operaționale conectate la `/api/v1` și structura meniului **Help**.

---

## 1. Estetică Apple-Style & Arhitectură Frontend (`frontend/`)

Interfața respectă principiile Apple Human Interface Guidelines:
* **Tipografie nativă:** `-apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", Inter, sans-serif`, cu anti-aliasing curat și `letter-spacing` subtil.
* **Suprafețe translucide (*frosted glass*):** Sidebar-ul (`.glass-sidebar`) și header-ul (`.glass-header`) folosesc `backdrop-filter: saturate(180%) blur(20px–24px)` peste variabilele `--bg-glass` / `--bg-glass-strong`.
* **Spațiere aerisită & micro-tranziții:** Carduri `.surface-card` cu colțuri rotunjite consecvente (`--radius-md`, `--radius-lg`) și tranziții fluide (`--transition-fast`, `--transition-smooth`).
* **Zero culori hardcodate în componente:** Conform regulii 7 din `AGENTS.md`, toate componentele consumă exclusiv variabile CSS semantice.

### Structura directoarelor (`frontend/src/`)
* `styles/tokens.css` — definițiile complete de Design Tokens pentru `[data-theme="light"]` și `[data-theme="dark"]`.
* `styles/themes/extra-themes.css` — teme suplimentare extensibile (`graphite`, `warm-paper`).
* `theme/themeRegistry.ts` & `theme/ThemeProvider.tsx` — registru de teme + sincronizare automată cu OS (`prefers-color-scheme`) pentru modul implicit `system` și persistență în SQLite (`PATCH /api/v1/settings`).
* `i18n/locales/ro.json`, `i18n/locales/en.json` & `i18n/I18nProvider.tsx` — dicționare complete **Română (`ro`)** și **Engleză (`en`)**, cu detectare automată din browser (`navigator.languages`) și sincronizare cu `GET/PATCH /api/v1/settings`.
* `api/types.ts` & `api/client.ts` — client REST/SSE complet tipat pentru `/api/v1`.
* `components/` — `LoginScreen`, `JobModal`, `FolderPickerModal`, `FileThumbnail`, `ImageLightboxModal`, `ImpactEstimator`, `HelpTooltip`, `StatusBadge`.
* `views/` — `DashboardView`, `LiveScanView`, `ReviewView`, `QuarantineView`, `ActivityLogView`, `HelpView`, `SettingsView`.

---

## 2. Sistem Extensibil de Teme (CSS Design Tokens)

Toate culorile aplicației sunt mapate prin variabile CSS semantice aplicate pe `<html data-theme="...">`:

| Categorie | Token-uri principale | Rol |
| :--- | :--- | :--- |
| **Suprafețe** | `--bg-canvas`, `--bg-surface`, `--bg-elevated`, `--bg-subtle`, `--bg-glass`, `--bg-glass-strong` | Fundal principal, carduri, modale, sidebar/header translucid |
| **Text** | `--text-primary`, `--text-secondary`, `--text-tertiary`, `--text-on-accent` | Ierarhie tipografică lizibilă cu contrast ridicat |
| **Borduri** | `--border-subtle`, `--border-strong`, `--border-focus` | Separatoare discrete și inele de focus accesibile |
| **Accent** | `--accent-primary`, `--accent-primary-hover`, `--accent-primary-soft` | Acțiuni principale, selecție activă, progres |
| **Status** | `--status-success`, `--status-warning`, `--status-danger`, `--status-info` (+ variante `-soft`) | Badge-uri `KEEP`, `QUARANTINE`, `Read-Only`, erori izolate |

### Cum adaugi o temă nouă de culoare
1. Adaugă un bloc `[data-theme="nume-tema"] { ... }` în `frontend/src/styles/themes/extra-themes.css` cu valorile token-urilor semantice.
2. Înregistrează slug-ul și cele 3 swatch-uri de previzualizare în `frontend/src/theme/themeRegistry.ts`.
3. Adaugă eticheta tradusă în `settings.themeNames.<slug>` din `ro.json` și `en.json`.

Backend-ul Rust (`PATCH /api/v1/settings`) acceptă nativ orice slug valid (`[a-z0-9_-]{1,32}`), astfel că temele noi sunt persistate în SQLite fără modificări în backend.

---

## 3. Ecrane Principale & Integrare `/api/v1`

Integrarea în dezvoltare folosește proxy Vite (`/api` → `http://127.0.0.1:8080`, configurabil prin `KEEPIO_BACKEND_URL`, cu `timeout: 0` pentru stream-uri SSE) plus middleware CORS în Axum (`backend/src/lib.rs`) pentru origini locale (`localhost`, `127.0.0.1`, `tauri://localhost`).

1. **Dashboard & Jobs (`DashboardView.tsx` + `JobModal.tsx`):**
   * Listă job-uri cu KPI-uri rezumat, status live, profil throttle, badge discret pentru programare activă (ex: `Zilnic · 03:00`) / filtre active și folderele asociate.
   * Formular creare/editare job: nume, folder carantină, profil `Silent` / `Balanced` / `Turbo`, listă de foldere cu **Prioritate**, bifă **Sursă de Adevăr (Read-Only)**, buton **Browse (`FolderPickerModal`)** conectat la `GET /api/v1/fs/browse`, două secțiuni pliabile Apple-style (**Filtre Fișiere** cu preseturi 1-click *Toate* / *Doar Poze* / *Poze & Video* / *Documente*, extensii excluse și dimensiune minimă + **Programare Automată** *Manual* / *Zilnic* / *Săptămânal* / *Lunar* + selector oră locală) și validare vizibilă per câmp (evidențiere roșie, mesaj sub câmp și auto-scroll + focus la primul câmp lipsă).
   * **Impact Estimator live (`ImpactEstimator.tsx`):** calculează determinist și instant 3 bare (*Viteză estimată*, *Încărcare NAS/CPU*, *Nivel de Siguranță*) și explică explicit de ce s-a modificat scorul la fiecare bifă sau profil.
2. **Scanare Live (`LiveScanView.tsx`):**
   * Abonat la stream-ul SSE `GET /api/v1/jobs/{id}/events` (`event: scan_progress`).
   * Afișează bara de progres, pipeline-ul de 4 etape (`indexing` → `partial_hashing` → `full_hashing` → `auto_keep`), fișiere scanate / nemodificate / procesate, erori I/O izolate, grupuri găsite și controale **Start / Pause / Resume / Cancel**.
3. **Review Duplicate Paginat, Preview Vizual & Keyboard-First (`ReviewView.tsx`):**
   * Încarcă paginat grupurile din `GET /api/v1/jobs/{id}/groups` cu filtrare (`pending` / `resolved` / `ignored` / `all`) și sortare (`size_desc` / `size_asc` / `count_desc`).
   * **Thumbnails & Lightbox (`FileThumbnail.tsx`, `ImageLightboxModal.tsx`):** fiecare fișier afișează un thumbnail pătrat (`loading="lazy"`, skeleton la încărcare, fallback curat cu iconiță specifică tipului de fișier pentru video/documente/arhive/audio sau fișiere corupte). Click pe thumbnail-ul unei imagini deschide modalul **Lightbox** (`?size=preview`, suport Dark/Light/teme, închidere cu `Esc` sau click în exterior) cu metadate discrete (nume, cale completă, dimensiune, status *Păstrat / Sursă de Adevăr* sau *Propunere Carantină*).
   * **Dry-Run (`POST /api/v1/jobs/{id}/dry-run`):** modal de simulare fără risc cu număr de grupuri afectate, fișiere de mutat, fișiere păstrate, **GB eliberați**, garanția explicită **0 fișiere din Read-Only atinse** și previzualizarea acțiunilor planificate.
   * **Apply Auto-Keep (`POST /api/v1/jobs/{id}/apply-auto-keep`)** și acțiuni per grup: **Resolve** (`POST /api/v1/groups/{id}/resolve`) și **Ignore Pair** (`POST /api/v1/groups/{id}/ignore`).
   * **Scurtături tastatură:** `↑` / `↓` navigare grupuri, `Enter` Resolve grup selectat, `I` Ignore Pair (dezactivate automat când focusul este într-un input/select sau când un modal este deschis).
4. **Carantină & Undo 1-Click (`QuarantineView.tsx`):**
   * Listează loturile din `GET /api/v1/quarantine/batches` și detaliile paginate din `GET /api/v1/quarantine/batches/{batch_id}`.
   * Afișează căile originale, căile în carantină și `restored_path` (evidențiind automat redenumirile **Zero Suprascriere `_1`, `_2`, `_3`**).
   * Permite **Restore 1-Click** pe întreg lotul sau pe un singur fișier.
5. **Jurnal de Activitate (`ActivityLogView.tsx`):**
   * Accesibil oricând din sidebar și header (cu badge discret când există erori sau atenționări recente), precum și direct de pe cardul fiecărui job (**„Vezi jurnal”**).
   * Conectat la `GET /api/v1/logs` și `DELETE /api/v1/logs`, cu filtre rapide (**Toate**, **Doar Erori & Atenționări**, **Per Job**), etichete semantice colorate (`Info`, `Succes`, `Atenție`, `Eroare`) și secțiune expandabilă pentru `details` (calea fișierului / eroarea exactă).
   * Retenția automată (`log_retention_days`: `7 / 30 / 90 zile`, plafon 10.000 rânduri, fără a atinge `quarantine_log`) este configurabilă direct din pagina **Setări** (`SettingsView.tsx`).

---

## 4. Structura Meniului Help & Ajutor Contextual

Meniul **Help** (`HelpView.tsx`) este alimentat din fișierele i18n (`ro.json` și `en.json`), garantând sincronizarea completă în ambele limbi:

1. **Căutare instantanee:** filtrează în timp real toate cele 3 secțiuni (titluri, categorii, tag-uri, scenarii și descrieri).
2. **Pornire rapidă (4 pași):** fluxul recomandat de la crearea job-ului Read-Only până la Dry-Run și Undo 1-Click.
3. **Dicționar complet de câmpuri și funcții (17 intrări):** acoperă fiecare setare și regulă cheie (*Read-Only*, *Prioritate folder*, *Silent*, *Balanced*, *Turbo*, *Folder Carantină*, *Dry-Run*, *Apply Auto-Keep*, *Resolve*, *Ignore Pair*, *Undo / Restore 1-Click*, *Zero Suprascriere `_1, _2, _3`*, *Indexare Incrementală & Excluderi OS*, *Retenție Jurnal de Activitate 7/30/90 zile*, *Filtre Fișiere per Job*, *Programare Automată / Scheduler* și *Protecție Opțională cu Parolă `KEEPIO_PASSWORD`*) cu 3 câmpuri structurate: **Ce face**, **Când să folosești** și **Impact viteză / siguranță**.
4. **Matricea de Combinații („Ce se întâmplă dacă...”):** explică scenarii concrete precum `Silent + Filtre Fișiere + Programare Automată`, `Silent + Read-Only`, `Turbo + Apply Auto-Keep`, `Toate folderele Read-Only + Dry-Run`, `Balanced + Priorități + Ignore Pair`, `Restore 1-Click cu coliziune Zero Suprascriere` și `Pause / Resume cu SQLite WAL`.
5. **Tooltip-uri discrete (`HelpTooltip.tsx`):** iconiță `?` lângă câmpurile cheie (*Read-Only*, *Prioritate*, *Profil performanță*, *Folder Carantină*, *Filtre Fișiere*, *Programare Automată*, *Dry-Run*, *Apply Auto-Keep*, *Ignore Pair*, *Zero Suprascriere*) cu link direct **„Vezi în Help →”** care deschide și evidențiază intrarea corespunzătoare în dicționar.
