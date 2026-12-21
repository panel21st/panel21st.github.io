# Panel de control 21st — versión Rust

Reescritura del panel de gestión de la legión 21st, **todo en Rust**: la interfaz es [Leptos](https://leptos.dev) compilado a
WebAssembly y corre entera en el navegador. No hay servidor propio: la página es estática (GitHub Pages) y los datos, el
login con Discord, los permisos y el tiempo real los da **Supabase**.

Mismas secciones, textos y aspecto que el original (se reutiliza su hoja de estilos), con mejoras de funcionamiento:

- **Permisos en el servidor**: las herramientas bloqueadas, los rangos y los campos de auditoría se controlan en la base (RLS,
  triggers y RPC), no solo en la pantalla.
- **Sin listas cortadas**: las consultas paginan solas (el original perdía filas pasadas las 1000).
- **Tiempo real con una sola conexión** para todas las tablas, con reconexión automática y actualizaciones agrupadas.
- **Hora de España peninsular (con cambio de horario automático) sincronizada con el servidor** en todos los cálculos de fechas y meses.
- **Anuncios seguros**: el HTML se limpia con una lista blanca estricta al mostrarlo, aunque se haya guardado algo malicioso.
- **Modales apilables**: una confirmación encima de otro modal ya no lo destruye; cerrar una confirmación cuenta como "no".
- **Login con PKCE** y renovación automática de la sesión; cerrar sesión limpia todo el estado.

## Estructura

| Carpeta | Contenido |
|---|---|
| `src/sb/` | Cliente de Supabase en Rust: REST (PostgREST), Auth (Discord + PKCE), Storage y Realtime |
| `src/api.rs`, `src/modelos.rs` | Datos compartidos y modelos |
| `src/config.rs` | Rangos, élites, planillas, tipos de evento, menú e íconos |
| `src/estado.rs`, `src/shell.rs` | Estado global, permisos de la interfaz, acceso, menú, barra superior y router |
| `src/ui/` | Avisos, modales, selector de fecha, retratos, anuncios |
| `src/vistas/` | Una vista por sección del menú |
| `public/` | CSS, imágenes y `config.json` |
| `supabase/` | Esquema SQL completo para un proyecto nuevo (ver `supabase/LEEME.md`) |

## Puesta en marcha

### 1. Supabase
1. Crear un proyecto en [supabase.com](https://supabase.com).
2. **SQL Editor** → pegar y ejecutar `supabase/schema.sql`.
3. **Authentication › Providers › Discord**: activarlo con el Client ID y Secret de una aplicación de
   [Discord Developers](https://discord.com/developers/applications). En Discord, en *OAuth2 › Redirects*, agregar
   `https://<tu-proyecto>.supabase.co/auth/v1/callback`.
4. **Authentication › URL Configuration**: en *Site URL* y *Redirect URLs* poner la dirección del panel
   (por ejemplo `https://<usuario>.github.io/<repo>/` y, para desarrollo, `http://localhost:8080/`).
5. **Authentication › Settings**: activar *Manual linking* (para "Vincular mi Discord").

### 2. Configuración del panel
Editar `public/config.json` con la URL del proyecto y la clave **anon public** (*Project Settings › API*). La clave anon es
pública por diseño: la seguridad la dan las políticas RLS del esquema.

```json
{ "supabase_url": "https://<tu-proyecto>.supabase.co", "supabase_anon_key": "<clave anon public>" }
```

### 3. Primer administrador
Entrar una vez con Discord y, en el SQL Editor, darse el rango de Administrador Web:

```sql
update perfiles set rango = 8, estado = 'aprobada' where discord_usuario = '<tu usuario de Discord>';
```

## Desarrollo

Requiere Rust con el target `wasm32-unknown-unknown` y [Trunk](https://trunkrs.dev):

```powershell
rustup target add wasm32-unknown-unknown
```

```powershell
trunk serve
```

Abre `http://localhost:8080` y recompila al guardar. En esta máquina el toolchain está en `D:\rust`;
`scripts\serve.cmd` ya fija las variables necesarias.

Pruebas unitarias (en la máquina local, no en WASM):

```powershell
cargo test
```

## Probar en local sin Supabase

`dev/` tiene un Supabase de mentira para probar el panel entero en esta máquina, sin servicios externos:
PostgreSQL 17 (`D:\pgsql`) con `schema.sql`, PostgREST (`D:\postgrest`) y `dev/gateway.py`. El gateway imita la
API de Supabase y reemplaza el login de Discord por una lista de cuentas de prueba. También imita Realtime (WebSocket
con el protocolo de Supabase, alimentado por triggers de `dev/solo_local.sql`; a diferencia de Supabase no filtra por
RLS) y Storage (archivos en `dev/storage`, aplicando las políticas de `storage.objects` del esquema). Necesita
`psycopg`, instalado en `D:\pylibs` (`python -m pip install --target D:\pylibs "psycopg[binary]"`).

1. `dev\base.cmd`: arranca Postgres y crea la base con datos de ejemplo (`dev\base.cmd reiniciar` la rehace).
2. Arrancar PostgREST (`dev\postgrest.cmd`), el gateway (`python dev\gateway.py`) y el panel (`scripts\serve.cmd`);
   están también en `.claude/launch.json`.
3. Abrir `http://localhost:8080`. En localhost el panel usa `public/local/config.json` (no se publica).

Cuentas de prueba: Bacara (Administrador Web), Kix (Capitán), Fives (pendiente de aprobación) y Novato (sin Discord).

Pruebas del esquema: `stubs.sql`, después `schema.sql`, después `supabase/test/pruebas.sql` (termina con
`TODAS LAS PRUEBAS OK`).

## Publicar en GitHub Pages

1. Subir el proyecto a un repositorio de GitHub.
2. *Settings › Pages › Source*: **GitHub Actions**.
3. Cada push a `main` corre las pruebas (Rust, y el esquema SQL con sus pruebas de seguridad sobre un Postgres 17) y,
   si pasan, compila y publica con `.github/workflows/pages.yml`. En los pull requests solo corre las pruebas.

Para compilar a mano: `trunk build --release --public-url /<repo>/` y subir la carpeta `dist/`.

## Copia de seguridad

`.github/workflows/copia.yml` exporta la base todos los lunes (o a mano desde *Actions › Copia de seguridad › Run
workflow*) y la guarda cifrada como artefacto durante 90 días. Necesita dos secretos en *Settings › Secrets and
variables › Actions*:

- `SUPABASE_DB_URL`: la cadena de conexión de Supabase (*Connect › Session pooler*), con la contraseña de la base.
- `COPIA_CLAVE`: la contraseña para cifrar la copia. Guardala aparte; sin ella la copia no se puede abrir.

Sin esos secretos el trabajo se saltea sin fallar. La copia incluye el esquema `public` y las cuentas, no las fotos
de los anuncios. Para abrirla: `gpg -d copia-AAAA-MM-DD.tar.gz.gpg | tar -xz`.
