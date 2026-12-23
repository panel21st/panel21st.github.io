# Base de datos (Supabase)

`schema.sql` deja un proyecto Supabase **nuevo** igual que el original (schema + migraciones 02 a 72), con endurecimiento extra. Cada cambio está marcado con `-- MEJORA:`. Se puede volver a correr sin romper nada.

## Aplicarlo

1. Creá el proyecto en supabase.com y abrí **SQL Editor → New query**.
2. Pegá todo `schema.sql` y tocá **Run**. Tiene que terminar sin errores.
3. En **Project Settings → API**, copiá la *Project URL* y la clave *anon public* a `public/config.json`.
4. Cargá los datos del original: `miembros`, `tropas`, `registros`, `reglamento`, `eventos`, `anuncios`, etc.
   - Exportalos del proyecto viejo como CSV o con `pg_dump --data-only`.
   - Hacelo desde el SQL Editor o con `service_role`. Así los triggers lo toman como "sistema" y respetan ids, autores y fechas.
   - Con `pg_dump`, los ids de `miembros` son *identity*: usá `OVERRIDING SYSTEM VALUE`. Después corré:
     `select setval(pg_get_serial_sequence('public.miembros','id'), (select max(id) from (select id from miembros union all select id from tropas) x));`
   - Lo mismo para las otras tablas con identity.
5. **La primera cuenta que entra queda como Administrador Web.** Entrá vos primero.

## Discord

1. En https://discord.com/developers/applications, creá una aplicación y andá a **OAuth2**.
   - Copiá el *Client ID* y el *Client Secret*.
   - En **Redirects**, agregá `https://<proyecto>.supabase.co/auth/v1/callback`.
2. En Supabase, andá a **Authentication → Sign In / Providers → Discord**: activalo y pegá el Client ID y el Secret.
3. Conviene desactivar el provider **Email** para que nadie pueda registrarse con mail. `crear_perfil` igual rechaza las altas que no son de Discord.
4. En **Authentication → URL Configuration**:
   - **Site URL**: la URL publicada, por ejemplo `https://panel21st.github.io/` (o `https://<usuario>.github.io/<repo>/`).
   - **Redirect URLs**: esa misma URL (con y sin `/`, o `https://<usuario>.github.io/<repo>/**`) y `http://localhost:8080/**` para desarrollo (`trunk serve`).

## Cambio de contrato para el cliente

| Qué | Detalle |
|---|---|
| **`perfiles` ya no se lee completa** | Solo la ven la propia cuenta y Mariscal o Administrador Web (Panel de administrador, Pendientes). Para mostrar autor o avatar de otras cuentas (Reporte de bugs, Cambios de nombre, Herramienta de ascensos, Perfil) hay que leer la vista **`perfiles_publicos (id, nombre, miembro_id, discord_avatar, creado_en)`**. Cualquier cuenta aprobada la puede leer. Si se sigue leyendo `perfiles`, no da error: solo devuelve tu propia fila. |
| **RPC nueva `ordenar_reglamento(p_orden bigint[])`** | Recibe los ids en el orden deseado y renumera `orden` 1..n en una sola transacción. Las secciones que no vienen en la lista van al final. Requiere Comandante en adelante. |
| **`registrar_actividad`** | Con `p_tipo = 'ent_esp'` ahora guarda `p_especializacion` (ASE, APE, RNE; ARC se guarda como RNE). Si viene vacía o es inválida queda en null, sin error. |
| **Resultados de una Try BU** | Cada ítem de `resultados.pasaron` trae además `meses` (AAAAMM en los que la try lo agregó a la BU). |
| **`inactividades.autor_perfil`** | Puede ser null si se borró la cuenta del autor. |
| **Mensajes nuevos o cambiados** | Ver la sección siguiente. |

## Qué endurece (resumen de `-- MEJORA:`)

**Autoría y fechas**
- Autor y fechas los pone el servidor, no el cliente: `eventos` (también al crear), temas y comentarios del Reporte de bugs (`editado_en` incluido), `inactividades`, `ascensos_revisiones`, `herramientas_bloqueadas` y `creado_en` de miembros, tropas y reglamento.
- `efectos_bu` solo lo escribe el servidor.
- Las RPC y el SQL Editor se reconocen con `es_sistema()`. Esto reemplaza la bandera `bd21.sistema`.

**Herramientas bloqueadas**
- Ahora se respetan también en la base para rango < 7: Calendario, Registrar actividad, Informar inactividad, BU (celdas rápidas, tropas, peticiones), Herramienta de ascensos, Cambios de nombre y Creador de anuncios (incluidas las fotos de Storage).
- Error: `Esta herramienta todavía no está habilitada para su uso.` (o el genérico de permiso, si lo frena el RLS).

**Cuentas**
- Siempre queda al menos un Administrador Web aprobado: `Tiene que quedar al menos una cuenta con Administrador Web.`
- Por la API solo se cambian `rango`, `rango_manual`, `miembro_id` y `estado`. Lo demás (Discord, datos declarados, suspensión, aprobación) se ignora.
- Pasar una cuenta a `aprobada` solo se puede con la RPC `aprobar_cuenta`: `Las cuentas se aprueban desde Pendientes, con el botón Aprobar.`
- Un Mariscal no puede dar rango 7 u 8, ni a mano, ni vinculando un miembro MRL, ni aprobando: `Solo el Administrador Web puede dar rango de Mariscal o Administrador Web.`
- Un Mariscal tampoco puede rechazar ni reabrir cuentas aprobadas de Comandante para arriba: `Los mariscales solo pueden rechazar cuentas de Capitán para abajo.`
- Dos altas simultáneas con la base vacía ya no quedan las dos como Administrador Web.

**Comandancia**
- Ahora es un solo criterio: rango web 6 o más, con cuenta aprobada y no suspendida.
- `anular_actividad` exige cuenta habilitada.

**BU desde ascensos**
- `aplicar_bu_revision` ya no confía en los efectos del cliente. Solo suma:
  - las columnas `misiones` o `ent_bu_part`;
  - meses que no sean futuros;
  - personas que estén en la BU ese mes y aparezcan nombradas en los informes;
  - como mucho una vez por informe en el que aparece cada persona.
- Lo que no cumple se descarta sin error.
- Al volver una revisión a borrador, se descuenta lo sumado en la BU.

**Reglamento**
- Una sección bloqueada no se edita ni se borra: `La sección está bloqueada: desbloqueala para editarla.` / `...para borrarla.`

**Calendario**
- Los organizadores que se agregan tienen que ser miembros activos: `Los organizadores tienen que ser miembros activos de la legión.`
- Se quitan los repetidos.
- La hora tiene que tener formato `HH:MM`.
- Hay límites de largo para título y descripción.

**Anuncios**
- El cuerpo se rechaza si trae `<script>`, `<iframe>`, `<object>`, `<embed>`, `<style>`, formularios, `on…=` o `javascript:`/`data:` dentro de etiquetas: `El anuncio tiene HTML no permitido (scripts, formularios o eventos).`
- La foto acepta el bucket `anuncios` de **cualquier** proyecto Supabase o una imagen `/img/anuncios/*.webp|jpg|png` de la web. Ya no está fija la URL del proyecto viejo.

**Inactividades**
- El mínimo de 1 semana se controla solo al crear (`El mínimo es de 1 semana.`). Por eso ya se puede cancelar un aviso en curso.
- "Hoy" es el de Argentina en todas las reglas de fecha.

**`perfiles` y funciones**
- `perfiles` restringida (ver contrato).
- `anon` no tiene acceso a nada.
- Las funciones internas no se pueden llamar por `/rpc`.

**Otros**
- Un duplicado que no sea el link ya no se disfraza de "link repetido".
- `restaurar_actividad` avisa si el link ya se volvió a usar.
- Deshacer una Try BU solo saca a la persona de los meses en los que la try la agregó.
- Ajustes de planilla más rápidos.
- Índices nuevos.
- Tamaños máximos para los JSON grandes.
- Mensajes "Rango Scope" pasan a "Administrador Web".

## Pruebas

En `test/` hay dos scripts para correr en un Postgres vacío (15 o más), en este orden:

1. `stubs.sql`: imita lo mínimo de Supabase (`auth`, `storage`, roles y publicación).
2. `../schema.sql`
3. `pruebas.sql`: simula cuentas con `set role authenticated` y `request.jwt.claims`. Corta con error si algo falla y termina con `NOTICE: TODAS LAS PRUEBAS OK`.

Por ejemplo:

```
createdb panel21_test
psql -v ON_ERROR_STOP=1 -d panel21_test -f supabase/test/stubs.sql -f supabase/schema.sql -f supabase/test/pruebas.sql
```

**No los corras en el proyecto real.**

## Cambios para una base ya creada

Los archivos de `cambios/` se pegan una vez en el SQL Editor de un proyecto que ya está en uso. En un proyecto nuevo no hacen falta: `schema.sql` ya los incluye.

## Tablas sin pantalla

El panel ya no tiene las secciones Reglamento ni Reporte de bugs. Sus tablas (`reglamento`, `foro_temas`, `foro_comentarios`) siguen en el esquema para no perder lo que tengan cargado, pero ninguna pantalla las usa.
