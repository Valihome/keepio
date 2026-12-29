# Keepio — Ghid de Deployment Docker Universal (Multi-Arch `amd64` & `arm64`)

Acest ghid acoperă pornirea rapidă a **Keepio** în Docker pe orice sistem (Linux, Windows, macOS, Raspberry Pi) și pe platforme NAS populare (**Synology Container Manager**, **Portainer**, **Unraid**), precum și construirea imaginilor Multi-Arch cu `docker buildx`.

---

## 1. Configurație și Variabile de Mediu

Imaginea Docker combină într-un singur container ușor (bazat pe `debian:bookworm-slim`):
* **Core Engine Rust** (`/usr/local/bin/keepio`) + **SQLite WAL** (`/data/keepio.db`)
* **Interfața Web Apple-Style** servită nativ din `/app/static` cu fallback SPA și API REST/SSE sub `/api/v1`
* **Entrypoint non-root (`PUID` / `PGID`)** via `gosu` (ajustează permisiunile exclusiv pe `/data`, fără a modifica vreodată permisiunile volumelor media din `/mnt`)
* **Healthcheck nativ** pe `http://127.0.0.1:8080/api/v1/health`

| Variabilă | Default | Rol |
| :--- | :--- | :--- |
| `KEEPIO_PORT` | `8080` | Portul expus pe host pentru interfața Web & API |
| `PUID` / `PGID` | `1000` / `1000` | UID/GID sub care rulează procesul `keepio` (identic cu owner-ul fișierelor pe Linux/NAS) |
| `TZ` | `UTC` | Fusul orar pentru loguri și timestamp-uri (ex: `Europe/Bucharest`) |
| `KEEPIO_BIND_ADDR` | `0.0.0.0:8080` | Adresa și portul intern al serverului Axum |
| `KEEPIO_DB_PATH` | `/data/keepio.db` | Calea fișierului SQLite WAL |
| `KEEPIO_BROWSE_ROOT` | `/mnt` | Directorul rădăcină expus de **Folder Picker** (`/api/v1/fs/browse`) |
| `KEEPIO_STATIC_DIR` | `/app/static` | Directorul cu build-ul frontend servit de Axum (omis în dev local cu Vite) |
| `KEEPIO_PASSWORD` | *(nesetat)* | Opțional: activează autentificarea prin cookie `HttpOnly` (TTL 7 zile, rate-limit per IP). Lăsat gol/nesetat = zero fricțiune în LAN local; recomandat la expunere prin Cloudflare Tunnel / reverse proxy |

> **IMPORTANT — Mutare Atomică Instantanee (Zero Copiere Fizică):**
> Pentru ca mutarea în carantină și **Restore 1-Click** să fie instantanee (`rename` atomic), folderul de carantină și folderele scanate trebuie să fie pe **același volum/filesystem**.
> Dacă ai toate pozele și backup-urile sub un share comun (ex: `/volume1/media`), cel mai eficient este să montezi direct părintele (`/volume1/media:/mnt/media`) și să configurezi carantina într-un subfolder precum `/mnt/media/.keepio-quarantine`.

> **Sursă de Adevăr (Defense-in-Depth `:ro`):**
> Poți monta arhiva principală în Docker cu sufixul `:ro` (ex: `/volume1/master-photos:/mnt/archive:ro`) și să bifezi **Read-Only** în job-ul Keepio — garantând protecție dublă atât la nivel de aplicație, cât și la nivel de kernel Docker.

---

## 2. Pornire Rapidă — Zero-Config One-Liner (`docker run`)

Pentru testare rapidă fără să clonezi repo-ul (folosind imaginea Multi-Arch publicată automat în GHCR la fiecare push pe `main` sau tag `v*` prin `.github/workflows/docker-publish.yml`):

```bash
docker run -d \
  --name keepio \
  --restart unless-stopped \
  -p 8080:8080 \
  -e PUID=$(id -u) -e PGID=$(id -g) -e TZ=Europe/Bucharest \
  -v "$(pwd)/data:/data" \
  -v "/calea/catre/media:/mnt/media" \
  -v "/calea/catre/carantina:/mnt/quarantine" \
  ghcr.io/<owner>/<repo>:latest
```

*(Pe Windows PowerShell, înlocuiește `$(id -u)` / `$(id -g)` cu `1000` și `$(pwd)` cu `${PWD}`.)*

Deschide browser-ul la `http://localhost:8080` (sau `http://<IP-HOST>:8080`).

---

## 3. Pornire cu Docker Compose — Generic (Linux / Windows / macOS)

1. Copiază șablonul de configurare și adaptează căile din `.env`:
   ```bash
   cp .env.example .env
   ```
   *(Pe Windows PowerShell: `Copy-Item .env.example .env`)*
2. Editează `.env` (`KEEPIO_DATA_DIR`, `KEEPIO_SCAN_DIR`, `KEEPIO_QUARANTINE_DIR`, `PUID`, `PGID`, `TZ`).
   - Pe Linux/NAS poți afla `PUID` și `PGID` cu comanda `id`.
3. Construiește și pornește containerul:
   ```bash
   docker compose up -d --build
   ```
4. Deschide browser-ul la `http://localhost:8080` (sau `http://<IP-HOST>:8080`).

---

## 4. Synology NAS (Container Manager / DSM 7.2+)

1. În **File Station**, creează un folder persistent pentru baza de date (ex: `/volume1/docker/keepio/data`) și un folder de carantină pe **același volum** cu pozele (ex: `/volume1/photos/.keepio-quarantine`).
2. Află `PUID` și `PGID` ale utilizatorului tău Synology (prin SSH cu `id`, tipic `PUID=1026`, `PGID=100`).
3. Deschide **Container Manager → Project → Create**:
   - Nume proiect: `keepio`
   - Cale: `/volume1/docker/keepio`
   - Lipește `docker-compose.yml` și configurează variabilele `.env` (sau direct volumele):
     ```yaml
     volumes:
       - /volume1/docker/keepio/data:/data
       - /volume1/photos:/mnt/photos
       # Opțional, arhivă principală strict Read-Only la nivel Docker:
       # - /volume1/archive:/mnt/archive:ro
     ```
4. Pornește proiectul și accesează `http://<IP-SYNOLOGY>:8080`. În Keepio, apasă **Browse** (pornește direct în `/mnt`) și lasă profilul pe **Silent** pentru funcționare Zero-Freeze pe HDD-urile NAS.

---

## 5. Portainer & Unraid

### Portainer (Stacks)
1. Mergi la **Stacks → Add stack**, denumește-l `keepio`.
2. Lipește conținutul din `docker-compose.yml` (folosind imaginea ta `keepio:local` sau din registry) și adaugă variabilele din `.env.example` în secțiunea **Environment variables** (`PUID`, `PGID`, `TZ`, `KEEPIO_PORT`, `KEEPIO_DATA_DIR`, `KEEPIO_SCAN_DIR`, `KEEPIO_QUARANTINE_DIR`).
3. Apasă **Deploy the stack**.

### Unraid (Docker / Compose Manager)
1. Pe Unraid, folosește **Compose Manager** cu `docker-compose.yml` sau creează un container manual:
   - **PUID:** `99` (`nobody`), **PGID:** `100` (`users`)
   - **Config / Data:** `/mnt/user/appdata/keepio` → `/data`
   - **Media + Carantină pe același share (mutare atomică):** `/mnt/user/media` → `/mnt/media` (setează `quarantine_dir` la `/mnt/media/.keepio-quarantine`)
   - **Port:** `8080` → `8080`

---

## 6. Build Local, Multi-Arch (`linux/amd64` + `linux/arm64`) & CI/CD GHCR

### Publicare Automată GitHub Actions
Workflow-ul `.github/workflows/docker-publish.yml` construiește și publică automat imaginea Multi-Arch (`linux/amd64`, `linux/arm64`) în `ghcr.io/<owner>/<repo>:latest` (și tag-ul de versiune) la fiecare push pe `main` sau tag `v*`, folosind exclusiv `GITHUB_TOKEN`.

### Build local (arhitectura curentă)
```bash
docker build -t keepio:local .
```

### Build Multi-Arch cu `docker buildx`
Pentru a construi o singură imagine universală pentru servere x86_64 (Intel/AMD Synology, Unraid, PC) și ARM64 (Raspberry Pi, Synology/QNAP ARM, Apple Silicon):

```bash
# 1. Creează și activează un builder multi-platform (o singură dată)
docker buildx create --name keepio-builder --driver docker-container --use
docker buildx inspect --bootstrap

# 2. Build & push către registry (Docker Hub / GHCR) pentru amd64 + arm64
docker buildx build \
  --platform linux/amd64,linux/arm64 \
  -t ghcr.io/<user>/keepio:latest \
  -t ghcr.io/<user>/keepio:0.2.0 \
  --push \
  .
```
