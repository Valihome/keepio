# Keepio — Schema Bazei de Date (SQLite) & Contract API (Faza 1 / MVP)

## 1. Configurare SQLite (Performanță & Siguranță)
Baza de date este un singur fișier local (`keepio.db`) deschis obligatoriu cu următoarele `PRAGMA` la fiecare conexiune:

```sql
PRAGMA journal_mode = WAL;          -- Permite citiri din UI în timp ce scanner-ul scrie
PRAGMA synchronous = NORMAL;        -- Echilibru optim viteză / siguranță în modul WAL
PRAGMA foreign_keys = ON;           -- Integritate referențială strictă
PRAGMA busy_timeout = 5000;         -- Previne erorile "database is locked" sub sarcină
PRAGMA temp_store = MEMORY;         -- Sortări și indexuri temporare în RAM
```

---

## 2. Schema Bazei de Date (DDL)

### 2.1. Setări Globale (`settings`)
```sql
CREATE TABLE settings (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
```

### 2.2. Profile / Job-uri de Scanare (`jobs` și `job_folders`)
```sql
CREATE TABLE jobs (
    id                    TEXT PRIMARY KEY,              -- UUID v4
    name                  TEXT NOT NULL,
    throttle_profile      TEXT NOT NULL DEFAULT 'silent', -- 'silent' | 'balanced' | 'turbo'
    scan_mode             TEXT NOT NULL DEFAULT 'exact',  -- Faza 1: 'exact'; Faza 2: 'media'
    quarantine_dir        TEXT NOT NULL,
    status                TEXT NOT NULL DEFAULT 'idle',   -- 'idle' | 'running' | 'paused' | 'completed' | 'cancelled' | 'failed'
    last_run_at           INTEGER,
    created_at            INTEGER NOT NULL,
    include_extensions    TEXT,                           -- v3: listă normalizată separată prin virgulă (ex: 'jpg,jpeg,png,mp4'); NULL = toate
    exclude_extensions    TEXT,                           -- v3: excluderi case-insensitive (ex: 'tmp,ds_store,thumbs.db')
    min_file_size_bytes   INTEGER NOT NULL DEFAULT 0,     -- v3: ignoră fișierele sub X octeți în Stage 1 (Walkdir)
    schedule_cron         TEXT,                           -- v3: 'daily' | 'weekly' | 'monthly' | NULL (manual)
    schedule_hour         INTEGER NOT NULL DEFAULT 3,     -- v3: ora locală de rulare (0..=23)
    last_scheduled_run_at TEXT                            -- v3: ISO 8601 al ultimei porniri din scheduler
);

CREATE TABLE job_folders (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id             TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    path               TEXT NOT NULL,
    priority           INTEGER NOT NULL DEFAULT 10,   -- Valoare mai mică = prioritate mai mare
    is_read_only       INTEGER NOT NULL DEFAULT 0,    -- 1 = Sursă de Adevăr (Read-Only)
    UNIQUE(job_id, path)
);
```

### 2.3. Indexul Incremental al Fișierelor (`files`)
```sql
CREATE TABLE files (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    path               TEXT NOT NULL UNIQUE,
    folder_id          INTEGER REFERENCES job_folders(id) ON DELETE SET NULL,
    size               INTEGER NOT NULL,
    mtime              INTEGER NOT NULL,
    partial_hash       TEXT,                          -- xxHash / blake3 (primii 64KB + ultimii 64KB)
    full_hash          TEXT,                          -- SHA-256 complet
    status             TEXT NOT NULL DEFAULT 'ok',    -- 'ok' | 'skipped' | 'error' | 'quarantined'
    error_message      TEXT,
    last_seen_at       INTEGER NOT NULL
);

CREATE INDEX idx_files_size         ON files(size) WHERE status = 'ok';
CREATE INDEX idx_files_partial_hash ON files(partial_hash) WHERE partial_hash IS NOT NULL;
CREATE INDEX idx_files_full_hash    ON files(full_hash) WHERE full_hash IS NOT NULL;
```

### 2.4. Grupuri de Duplicate & Recomandări (`duplicate_groups`, `duplicate_items`)
```sql
CREATE TABLE duplicate_groups (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id             TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    match_type         TEXT NOT NULL DEFAULT 'exact',
    hash_signature     TEXT NOT NULL,
    file_size          INTEGER NOT NULL,
    item_count         INTEGER NOT NULL,
    reclaimable_bytes  INTEGER NOT NULL,
    status             TEXT NOT NULL DEFAULT 'pending' -- 'pending' | 'resolved' | 'ignored'
);

CREATE TABLE duplicate_items (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    group_id           INTEGER NOT NULL REFERENCES duplicate_groups(id) ON DELETE CASCADE,
    file_id            INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    recommendation     TEXT NOT NULL,                 -- 'KEEP' | 'QUARANTINE'
    reason             TEXT NOT NULL
);

CREATE INDEX idx_dup_groups_job_status ON duplicate_groups(job_id, status);
```

### 2.5. Listă de Excepții (`ignored_pairs`)
```sql
CREATE TABLE ignored_pairs (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    file_path_a        TEXT NOT NULL,                 -- Ordonat alfabetic: path_a < path_b
    file_path_b        TEXT NOT NULL,
    created_at         INTEGER NOT NULL,
    UNIQUE(file_path_a, file_path_b)
);
```

### 2.6. Carantină & Undo 1-Click (`quarantine_batches`, `quarantine_log`)
```sql
CREATE TABLE quarantine_batches (
    id                 TEXT PRIMARY KEY,              -- UUID v4
    job_id             TEXT REFERENCES jobs(id) ON DELETE SET NULL,
    files_count        INTEGER NOT NULL,
    total_bytes        INTEGER NOT NULL,
    created_at         INTEGER NOT NULL,
    restored_at        INTEGER
);

CREATE TABLE quarantine_log (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_id           TEXT NOT NULL REFERENCES quarantine_batches(id) ON DELETE CASCADE,
    file_id            INTEGER REFERENCES files(id) ON DELETE SET NULL,
    original_path      TEXT NOT NULL,
    quarantine_path    TEXT NOT NULL,                 -- Calea finală reală în carantină (după Zero Suprascriere `_1, _2, _3`)
    restored_path      TEXT,                          -- Calea finală reală la Restore (dacă a existat coliziune `_1, _2, _3`)
    file_size          INTEGER NOT NULL,
    full_hash          TEXT NOT NULL,
    reason             TEXT NOT NULL,
    status             TEXT NOT NULL DEFAULT 'quarantined', -- 'quarantined' | 'restored' | 'purged'
    moved_at           INTEGER NOT NULL,
    restored_at        INTEGER
);

CREATE INDEX idx_quarantine_batch ON quarantine_log(batch_id, status);
```

### 2.7. Jurnal de Activitate (`activity_logs`)
```sql
CREATE TABLE activity_logs (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id     TEXT REFERENCES jobs(id) ON DELETE SET NULL,
    level      TEXT NOT NULL,                         -- 'info' | 'success' | 'warn' | 'error'
    category   TEXT NOT NULL,                         -- 'scan' | 'quarantine' | 'restore' | 'system' | 'scheduler'
    message    TEXT NOT NULL,                         -- Mesaj clar pe înțelesul utilizatorului
    details    TEXT,                                  -- Detalii opționale: cale fișier, batch_id, eroare tehnică
    created_at INTEGER NOT NULL                       -- Unix timestamp (secunde)
);

CREATE INDEX idx_activity_logs_created_at ON activity_logs(created_at DESC, id DESC);
CREATE INDEX idx_activity_logs_level      ON activity_logs(level, created_at DESC);
CREATE INDEX idx_activity_logs_job_id     ON activity_logs(job_id, created_at DESC);
```

> **Retenție automată (Auto-Pruning):** La pornirea serverului și la finalul fiecărui job, Keepio șterge automat exclusiv din `activity_logs` intrările mai vechi de `log_retention_days` (setare în `settings`, default `30`, opțiuni UI `7 / 30 / 90` zile) și păstrează maxim ultimele **10.000** de rânduri. Tabela `quarantine_log` nu este atinsă niciodată.

> **Regula Zero Suprascriere:** Atât la mutarea în carantină, cât și la Restore, destinația este trecută prin `resolve_unique_path(path)`. Dacă fișierul destinație există deja, se generează automat un sufix numeric incremental înainte de extensie (`nume_1.ext`, `nume_2.ext`, `nume_3.ext`), iar calea finală reală se salvează în `quarantine_log` (`quarantine_path` / `restored_path`).

---

## 3. Contract API REST (v1)

Prefix comun: `/api/v1`

> **Protecție Opțională cu Parolă (`KEEPIO_PASSWORD`):** Dacă variabila de mediu `KEEPIO_PASSWORD` este setată și negoală, toate rutele `/api/v1/*` (inclusiv `/api/v1/files/{id}/thumbnail` și SSE `/events`) necesită un cookie valid `keepio_session` (`HttpOnly`) — altfel returnează `401 Unauthorized`. Excepții publice: `/api/v1/health`, `/api/v1/auth/status`, `/api/v1/auth/login`, `/api/v1/auth/logout`. Folosirea cookie-ului `HttpOnly` permite încărcarea securizată a imaginilor în `<img src="/api/v1/files/:id/thumbnail">` fără a expune tokenuri în URL.

### 3.1. Autentificare Opțională (`KEEPIO_PASSWORD`), Sistem, Navigare Filesystem & Setări
| Metodă | Endpoint | Descriere |
| :--- | :--- | :--- |
| `GET` | `/api/v1/health` | Status server (`"ok"`), versiune Keepio (`"0.2.0"`), număr nuclee CPU (`cpu_cores`) și mod de rulare (`"docker"` / `"desktop"`). Public (exceptat de la autentificare). |
| `GET` | `/api/v1/auth/status` | Returnează `{ "auth_enabled": bool, "authenticated": bool }`. Public. Când `KEEPIO_PASSWORD` lipsește sau este goală, returnează `{ "auth_enabled": false, "authenticated": true }`. |
| `POST` | `/api/v1/auth/login` | Primește `{ "password": "..." }`. Compară parola în timp constant (keyed BLAKE3 digest per proces), aplică rate-limiting în memorie per IP (`CF-Connecting-IP` / `X-Forwarded-For` / `X-Real-IP` / peer IP — max. **5 încercări eșuate / minut** → `429 Too Many Requests` cu `Retry-After`). La succes generează un token de sesiune aleatoriu de 32 octeți CSPRNG (TTL 7 zile în memorie) și setează cookie-ul `keepio_session` cu `HttpOnly; SameSite=Lax; Path=/; Max-Age=604800` (plus `Secure` când cererea vine pe HTTPS / `X-Forwarded-Proto: https`). |
| `POST` | `/api/v1/auth/logout` | Invalidează sesiunea din memorie și șterge cookie-ul `keepio_session` (`Max-Age=0`). Public. |
| `GET` | `/api/v1/fs/browse?path=<optional>` | Navigare sigură exclusiv pe directoare (pentru **Folder Picker**). Fără `path`: pe Windows listează partițiile/discurile disponibile (`C:\`, `D:\`, ...); pe Linux/macOS listează `/` (sau directorul definit în variabila de mediu `KEEPIO_BROWSE_ROOT`, util în Docker/NAS). Cu `path`: validează existența directorului (`404`/`400`), returnează `{ "current_path", "parent_path", "entries": [{ "name", "path" }] }` sortat alfabetic, ignorând fișierele și folderele fără permisiuni. |
| `GET` | `/api/v1/logs` | Listează **Jurnalul de Activitate** paginat (`?page=1&limit=50`), ordonat descrescător după `created_at` și `id`, cu filtre opționale `level` (`info`, `success`, `warn`, `error`, sau listă separată prin virgulă ex: `warn,error`), `job_id` și `category` (`scan`, `quarantine`, `restore`, `system`, `scheduler`). Include contoare globale `warn_count` și `error_count` pentru badge-ul din UI. |
| `DELETE` | `/api/v1/logs` | Golește istoricul de loguri (`?job_id=...` opțional) și returnează `{ "deleted": <count> }`. |
| `GET` | `/api/v1/settings` | Returnează setările curente (default: `theme: "system"`, `language: "ro"`, `throttle_profile: "silent"`, `log_retention_days: 30`). |
| `PATCH` | `/api/v1/settings` | Actualizează parțial setările validate (`theme`, `language`, `throttle_profile`, `log_retention_days` în intervalul `1..=3650`, opțiuni UI `7 / 30 / 90`) în SQLite și returnează configurația rezultată. |

### 3.2. Management Job-uri & Control Scanare
| Metodă | Endpoint | Descriere |
| :--- | :--- | :--- |
| `GET` | `/api/v1/jobs` | Listează toate profilurile/job-urile salvate (`{ "jobs": [...] }`). |
| `POST` | `/api/v1/jobs` | Creează un job nou (nume, foldere + priorități + `is_read_only`, profil throttle, `quarantine_dir`, filtre opționale `include_extensions`, `exclude_extensions`, `min_file_size_bytes` și programare `schedule_cron` + `schedule_hour`). Normalizare automată a extensiilor (fără `.` la început, lowercase, deduplicate) și validare strictă (`schedule_cron` ∈ `daily\|weekly\|monthly\|null`, `schedule_hour` ∈ `0..=23`, `min_file_size_bytes >= 0`). |
| `GET` | `/api/v1/jobs/{id}` | Returnează detaliile unui job (inclusiv filtrele și programarea) și folderele asociate. |
| `PUT` / `PATCH` | `/api/v1/jobs/{id}` | Modifică configurația unui job existent (acceptă aceleași câmpuri de filtrare și programare, cu golire explicită prin `null` sau `""`; blocat cu `409` dacă job-ul rulează sau e în pauză). |
| `DELETE` | `/api/v1/jobs/{id}` | Șterge job-ul (fără a atinge fișierele utilizatorului; blocat cu `409` dacă e activ). |
| `POST` | `/api/v1/jobs/{id}/start` | Pornește scanarea incrementală asincronă (`202 Accepted`). |
| `POST` | `/api/v1/jobs/{id}/pause` | Pune pauză curată (`status = "paused"`). |
| `POST` | `/api/v1/jobs/{id}/resume` | Reia scanarea din punctul oprit (`status = "running"`). |
| `POST` | `/api/v1/jobs/{id}/cancel` | Oprește scanarea curentă (`status = "cancelled"`). |
| `GET` | `/api/v1/jobs/{id}/events` | **SSE:** Stream live (`event: scan_progress`) cu `status`, `stage` (`indexing`, `partial_hashing`, `full_hashing`, `auto_keep`, `completed`, `paused`, `cancelled`, `failed`), `files_scanned`, `files_unchanged`, `files_processed`, `files_total`, `errors_skipped`, `groups_found`. |

### 3.3. Review Duplicate, Preview Vizual & Mod Dry-Run
| Metodă | Endpoint | Descriere |
| :--- | :--- | :--- |
| `GET` | `/api/v1/files/{id}/thumbnail` | Returnează thumbnail/preview JPEG generat în Rust pur (`image`: JPG, PNG, WebP, GIF, BMP) pentru fișierul cu `id` din tabela `files`. Parametru opțional `?size=thumb\|preview` (`thumb` = implicit, max `256px`; `preview` = max `1280px`; altfel `400`). **Anti Path Traversal:** calea este citită exclusiv din SQLite după `id` (`404` dacă ID-ul sau fișierul nu există). Decodarea/redimensionarea rulează non-blocking în `spawn_blocking`, cu cache determinist pe disc în folderul `thumbnails/` lângă `KEEPIO_DB_PATH` (`id` + `mtime` + hash + `size`) și headere `Cache-Control: public, max-age=86400`, `X-Keepio-Cache: HIT\|MISS`. Pentru fișiere non-imagine sau corupte returnează curat `415 Unsupported Media Type` (fără `500` și fără panic). |
| `GET` | `/api/v1/jobs/{id}/groups` | Grupuri de duplicate **paginat** (`?page=1&limit=25&status=pending\|resolved\|ignored\|all&sort=size_desc\|size_asc\|count_desc`). |
| `POST` | `/api/v1/jobs/{id}/dry-run` | Simulează Auto-Keep pe grupurile `pending` fără a atinge discul și returnează rezumatul (`groups_affected`, `files_to_quarantine`, `files_to_keep`, `reclaimable_bytes`, `reclaimable_gb`, `actions`). |
| `POST` | `/api/v1/groups/{group_id}/resolve` | Mută în carantină fișierele selectate (`{ "quarantine_file_ids": [...] }` opțional; implicit cele recomandate `QUARANTINE`). Refuză cu `400` mutarea fișierelor din foldere Read-Only sau golirea completă a unui grup. |
| `POST` | `/api/v1/groups/{group_id}/ignore` | Marchează grupul ca `ignored` și salvează toate perechile `(path_a < path_b)` în `ignored_pairs`. |
| `POST` | `/api/v1/jobs/{id}/apply-auto-keep` | Trimite în bloc în carantină (un singur `batch_id`) toate duplicatele 100% exacte `pending` marcate `QUARANTINE`, cu `resolve_unique_path` și verificare SHA-256 pe mutări cross-device. |

### 3.4. Carantină & Undo 1-Click
| Metodă | Endpoint | Descriere |
| :--- | :--- | :--- |
| `GET` | `/api/v1/quarantine/batches` | Listează toate loturile din carantină (`{ "batches": [...] }`, cu contoare live `quarantined_count` / `restored_count` / `purged_count`). |
| `GET` | `/api/v1/quarantine/batches/{batch_id}` | Listează detaliile lotului și fișierele din `quarantine_log` (**paginat**: `?page=1&limit=25&status=quarantined\|restored\|purged\|all`). |
| `POST` | `/api/v1/quarantine/batches/{batch_id}/restore` | **Undo 1-Click** pe întreg lotul, cu `resolve_unique_path` și persistența `restored_path`. |
| `POST` | `/api/v1/quarantine/items/{log_id}/restore` | Restaurează un singur fișier din carantină (`409` dacă nu are `status = 'quarantined'`). |
| `DELETE` | `/api/v1/quarantine/batches/{batch_id}` | Golire definitivă manuală (`confirm=true`) — rezervat pentru faza ulterioară de administrare carantină. |
