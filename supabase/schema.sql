-- =====================================================================================================================
--  PANEL DE CONTROL 21st — Esquema consolidado para un proyecto Supabase NUEVO
--
--  Deja la base igual que el original después de schema.sql + migracion_02 … migracion_72 (las dos 63 —
--  63_baja_miembros y 63_hardening— son independientes; se aplicaron en orden alfabético: baja, después hardening),
--  pero escrito de una vez y limpio, más el endurecimiento marcado con  -- MEJORA:.
--
--  Cómo usarlo: Supabase > SQL Editor > New query > pegar TODO > Run.  Se puede volver a ejecutar sin romper nada
--  (create … if not exists / create or replace / drop … if exists). Pensado para un proyecto vacío: no migra una base vieja.
--
--  Contrato con el cliente: se mantienen EXACTOS los nombres de tablas, columnas, RPC, parámetros y textos de error.
--  Cambio de contrato (único): `perfiles` ya no se lee completa por cualquiera; para nombres/avatares de otras cuentas
--  existe la vista `perfiles_publicos (id, nombre, miembro_id, discord_avatar, creado_en)`. Además hay una RPC nueva,
--  `ordenar_reglamento(p_orden bigint[])`. Ver LEEME.md.
-- =====================================================================================================================

-- =====================================================================================================================
--  0. UTILIDADES PURAS (no leen tablas)
-- =====================================================================================================================

-- MEJORA: "lo hizo el sistema" = la escritura NO viene directo de la API (anon/authenticated), sino de una función
-- SECURITY DEFINER (corre como su dueño), de un job o del SQL Editor. Reemplaza la bandera de sesión `bd21.sistema`
-- (S10) y el `current_user in ('postgres', …)` repetido. Es SECURITY INVOKER a propósito: mira el rol de quien llama.
create or replace function public.es_sistema() returns boolean
language sql stable set search_path = public as $$
  select current_user not in ('authenticated', 'anon');
$$;

-- MEJORA (B5): un solo "hoy" para todas las reglas de fecha: el de España (el servidor de Supabase está en UTC).
create or replace function public.hoy_es() returns date
language sql stable set search_path = public as $$
  select (now() at time zone 'Europe/Madrid')::date;
$$;

create or replace function public.categoria_de_grado(p_grado text) returns text
language sql immutable set search_path = public as $$
  select case
    when g in ('SDO', 'SDO2', 'SDO1') then 'soldados'
    when g in ('CBO', 'CBO2', 'CBO1', 'CBOM') then 'cabos'
    when g in ('SGT', 'SGT2', 'SGT1', 'SGTM') then 'suboficiales'
    when g in ('STTE', 'TTE', 'TTE2', 'TTE1', 'CPT', 'CPT1', 'CPTM') then 'oficiales'
    when g in ('CMD', 'CMD1', 'CMDM', 'CMDB', 'MRL') then 'comandantes'
  end from (select upper(regexp_replace(coalesce(p_grado, ''), '[°º\s]', '', 'g')) g) x;
$$;

create or replace function public.es_elite(p_elite text) returns boolean
language sql immutable set search_path = public as $$ select coalesce(p_elite, '') in ('RNE', 'ASE', 'APE', 'ARC'); $$;

-- ¿Corresponde a la Legión? (Sargento para arriba, o élite)
create or replace function public.es_de_legion(p_grado text, p_elite text) returns boolean
language sql immutable set search_path = public as $$
  select coalesce(public.categoria_de_grado(p_grado) in ('suboficiales', 'oficiales', 'comandantes'), false) or public.es_elite(p_elite);
$$;

create or replace function public.rango_web(p_grado text, p_elite text) returns integer
language sql immutable set search_path = public as $$
  select case
    when g = 'MRL' then 7
    when public.categoria_de_grado(g) = 'comandantes' then 6
    when g like 'CPT%' then 5
    when public.categoria_de_grado(g) = 'oficiales' then 4
    when public.categoria_de_grado(g) = 'suboficiales' then 3
    when public.es_elite(p_elite) then 2
    else 1
  end from (select upper(regexp_replace(coalesce(p_grado, ''), '[°º\s]', '', 'g')) g) x;
$$;

create or replace function public.nombre_plano(t text) returns text
language sql immutable set search_path = public as $$
  select regexp_replace(translate(lower(coalesce(t, '')), 'áéíóúàèìòùäëïöüâêîôûñç', 'aeiouaeiouaeiouaeiounc'), '[^a-z0-9]', '', 'g');
$$;

-- STEAM_X:Y:Z o SteamID64 -> SteamID64 (null si no es válido)
create or replace function public.steam_a64(p text) returns text
language plpgsql immutable set search_path = public as $$
declare m text[]; t text := trim(coalesce(p, ''));
begin
  m := regexp_match(t, '^STEAM_[0-5]:([01]):([0-9]{1,10})$', 'i');
  if m is not null then return (76561197960265728::numeric + m[2]::numeric * 2 + m[1]::numeric)::text; end if;
  if t ~ '^7656119[0-9]{10}$' then return t; end if;
  return null;
end $$;

-- SteamID64 -> STEAM_0:X:Y
create or replace function public.steam_desde64(p text) returns text
language plpgsql immutable set search_path = public as $$
declare v numeric;
begin
  if p is null or p !~ '^7656119[0-9]{10}$' then return null; end if;
  v := p::numeric - 76561197960265728;
  return 'STEAM_0:' || (v % 2)::text || ':' || floor(v / 2)::text;
end $$;

-- Rango horario de un evento. Si la hora de fin es menor o igual que la de inicio, termina al día siguiente.
-- Sin hora de fin: 2 horas.
create or replace function public.rango_evento(p_fecha date, p_hora text, p_hora_fin text) returns tsrange
language sql immutable set search_path = public as $$
  select case when coalesce(p_hora, '') !~ '^\d{1,2}:\d{2}' then null else
    tsrange(p_fecha + substring(p_hora from '^\d{1,2}:\d{2}')::time,
            case when coalesce(p_hora_fin, '') ~ '^\d{1,2}:\d{2}$' then
                   p_fecha + p_hora_fin::time
                   + case when p_hora_fin::time <= substring(p_hora from '^\d{1,2}:\d{2}')::time then interval '1 day' else interval '0' end
                 else p_fecha + substring(p_hora from '^\d{1,2}:\d{2}')::time + interval '2 hours' end, '[)') end;
$$;

create or replace function public.primero_mes_siguiente() returns date
language sql stable set search_path = public as $$
  select (date_trunc('month', now() at time zone 'Europe/Madrid') + interval '1 month')::date;
$$;

-- =====================================================================================================================
--  1. TABLAS
-- =====================================================================================================================

-- ---------------------------------------------------------------- ajustes (modo_abierto ya no se usa: solo compatibilidad)
create table if not exists public.ajustes (
  clave text primary key,
  valor jsonb not null
);

-- ---------------------------------------------------------------- miembros (la Legión: SGT en adelante o élites)
create table if not exists public.miembros (
  id                 bigint generated always as identity primary key,
  nombre             text not null,
  categoria          text not null,
  grado              text default '',
  numero_clon        text default '',
  nombre_jedi        text default '',
  nombre_iconico     text default 'No',
  steam_id           text default '',
  steam_id64         text default '',
  job                text default '',
  discord_id         text default '',
  elite              text default '',
  fecha_rango        date,
  fecha_ingreso      date,
  notas              text default '',
  activo             boolean not null default true,
  creado_en          timestamptz not null default now(),
  orden              integer,
  modelo             text constraint miembros_modelo_check check (modelo is null or modelo in ('iconico', 'bu', 'gm')),
  nombres_anteriores text[] not null default '{}',
  baja_desde         date,
  baja_en            timestamptz,
  rango_staff        text constraint miembros_rango_staff_check check (rango_staff is null or rango_staff in (
                       'Ejecutivo Unity', 'Director/a de Event Masters', 'Director/a de Moderadores', 'Game Leader', 'Senior Mod',
                       'Game Master', 'Moderador de Élite', 'Event Master', 'Moderador/a'))
);
create unique index if not exists miembros_iconico_unico on public.miembros (lower(nombre_iconico))
  where nombre_iconico is not null and nombre_iconico <> '' and lower(nombre_iconico) <> 'no';

-- ---------------------------------------------------------------- tropas (soldados y cabos sin élite; misma numeración)
create table if not exists public.tropas (
  id                 bigint primary key,
  nombre             text not null,
  categoria          text not null,
  grado              text default '',
  numero_clon        text default '',
  nombre_jedi        text default '',
  nombre_iconico     text default 'No',
  steam_id           text default '',
  steam_id64         text default '',
  job                text default '',
  discord_id         text default '',
  elite              text default '',
  fecha_rango        date,
  fecha_ingreso      date,
  notas              text default '',
  activo             boolean not null default true,
  creado_en          timestamptz not null default now(),
  orden              integer,
  modelo             text constraint tropas_modelo_check check (modelo is null or modelo in ('iconico', 'bu', 'gm')),
  nombres_anteriores text[] not null default '{}'
);
-- Comparte la secuencia de miembros.id: una persona conserva su id al pasar de tropa a Legión.
do $$
begin
  execute format('alter table public.tropas alter column id set default nextval(%L::regclass)',
                 pg_get_serial_sequence('public.miembros', 'id'));
end $$;

-- ---------------------------------------------------------------- perfiles (una fila por cuenta)
create table if not exists public.perfiles (
  id                   uuid primary key references auth.users(id) on delete cascade,
  nombre               text not null default '',
  rango                int  not null default 0 constraint perfiles_rango_check check (rango between 0 and 8),   -- MEJORA: 0..8
  creado_en            timestamptz not null default now(),
  miembro_id           bigint references public.miembros(id) on delete set null,
  estado               text not null default 'datos'
                         constraint perfiles_estado_check check (estado in ('datos', 'pendiente', 'aprobada', 'rechazada')),
  aprobado_por         uuid references public.perfiles(id) on delete set null,
  aprobado_en          timestamptz,
  decl_grado           text,
  decl_clon            text,
  decl_jedi            text,
  decl_discord         text,
  decl_steam           text,
  rango_manual         boolean not null default false,
  discord_id           text,
  discord_usuario      text,
  discord_nombre       text,
  discord_avatar       text,
  discord_vinculado_en timestamptz,
  suspendida           boolean not null default false,
  suspendida_en        timestamptz,
  suspendida_por       uuid,
  notif_vistas_en      timestamptz not null default now()
);
create unique index if not exists perfiles_miembro_unico on public.perfiles (miembro_id) where miembro_id is not null;
create unique index if not exists perfiles_discord_id_unico on public.perfiles (discord_id) where discord_id is not null;

-- ---------------------------------------------------------------- registros (cada celda de las planillas)
create table if not exists public.registros (
  id              bigint generated always as identity primary key,
  categoria       text   not null,
  anio            int    not null,
  mes             int    not null check (mes between 1 and 12),
  periodo         text   not null default '',
  miembro_id      bigint not null,                 -- sin FK: puede ser de miembros o de tropas (lo valida un trigger)
  columna         text   not null,
  valor           text,
  bloqueado       boolean not null default false,
  actualizado_por uuid references auth.users(id) on delete set null,
  actualizado_en  timestamptz not null default now(),
  constraint registros_celda_unica unique (categoria, anio, mes, periodo, miembro_id, columna)
);
create index if not exists registros_mes_idx on public.registros (categoria, anio, mes, periodo);
-- MEJORA (P1/P7): índices para la lista de la BU y para las celdas de una persona
create index if not exists registros_plantel_idx on public.registros (anio, mes, miembro_id)
  where categoria = 'bu' and columna = '_plantel' and valor is not null;
create index if not exists registros_miembro_idx on public.registros (miembro_id);

-- ---------------------------------------------------------------- eventos (Calendario)
create table if not exists public.eventos (
  id            bigint generated always as identity primary key,
  fecha         date not null,
  hora          text default '',
  titulo        text not null,
  tipo          text default '',
  descripcion   text default '',
  creado_por    uuid references auth.users(id) on delete set null,
  creado_en     timestamptz not null default now(),
  organizadores bigint[] not null default '{}',
  especialidad  text check (especialidad in ('asalto', 'apoyo', 'recon')),
  hora_fin      text check (hora_fin is null or hora_fin ~ '^\d{1,2}:\d{2}$')
);
create index if not exists eventos_fecha_idx on public.eventos (fecha);

-- ---------------------------------------------------------------- reglamento
create table if not exists public.reglamento (
  id         bigint generated always as identity primary key,
  orden      int not null default 0,
  datos      jsonb not null default '{}'::jsonb,
  bloqueado  boolean not null default false,
  creado_en  timestamptz not null default now()
);

-- ---------------------------------------------------------------- tipos de actividad y en qué columna suma cada uno
create table if not exists public.tipos_actividad (
  id      text primary key,
  nombre  text not null,
  orden   int  not null default 0,
  activo  boolean not null default true
);
create table if not exists public.tipos_actividad_efectos (
  tipo     text not null references public.tipos_actividad(id) on delete cascade,
  registro text not null,                 -- oficiales | suboficiales | elites | bu
  columna  text not null,
  rol      text not null default 'todos', -- todos | autor | acompanante | ayudante
  primary key (tipo, registro, columna, rol)
);

-- ---------------------------------------------------------------- actividades registradas
create table if not exists public.actividades (
  id              bigint generated always as identity primary key,
  tipo            text not null references public.tipos_actividad(id),
  fecha           date not null,
  hora            text not null default '',
  link            text not null,
  notas           text not null default '',
  autor_perfil    uuid references auth.users(id) on delete set null,
  autor_miembro   bigint references public.miembros(id) on delete set null,
  participantes   bigint[] not null default '{}',
  efectos         jsonb not null default '[]',
  anulada         boolean not null default false,
  anulada_por     uuid references auth.users(id) on delete set null,
  anulada_en      timestamptz,
  creado_en       timestamptz not null default now(),
  especializacion text check (especializacion in ('ASE', 'APE', 'RNE')),
  ayudantes       bigint[] not null default '{}',
  rechazada       boolean not null default false,
  rechazo_motivo  text,
  resultados      jsonb
);
create unique index if not exists actividades_link_unico on public.actividades (link) where not anulada;
create index if not exists actividades_fecha_idx on public.actividades (fecha desc);
-- MEJORA (P5/P8): búsquedas por participante (@>) y listados por fecha de carga / tipo
create index if not exists actividades_participantes_idx on public.actividades using gin (participantes);
create index if not exists actividades_creado_en_idx on public.actividades (creado_en desc);
create index if not exists actividades_tipo_fecha_idx on public.actividades (tipo, fecha desc);

-- ---------------------------------------------------------------- Reporte de bugs (foro)
-- (Las FK de autor siguen en cascada: los modelos del cliente esperan autor no nulo.)
create table if not exists public.foro_temas (
  id               bigserial primary key,
  titulo           text not null check (length(trim(titulo)) between 1 and 120),
  texto            text not null default '' check (length(texto) <= 5000),
  autor            uuid not null default auth.uid() references public.perfiles(id) on delete cascade,
  fijado           boolean not null default false,
  creado_en        timestamptz not null default now(),
  editado_en       timestamptz,
  ultima_actividad timestamptz not null default now()
);
create table if not exists public.foro_comentarios (
  id         bigserial primary key,
  tema_id    bigint not null references public.foro_temas(id) on delete cascade,
  texto      text not null check (length(trim(texto)) between 1 and 5000),
  autor      uuid not null default auth.uid() references public.perfiles(id) on delete cascade,
  creado_en  timestamptz not null default now(),
  editado_en timestamptz,
  firma      text check (firma in ('comandancia', 'admin'))
);
create index if not exists foro_comentarios_tema on public.foro_comentarios (tema_id, creado_en);
comment on column public.foro_comentarios.firma is 'null = firma propia; comandancia = Comandancia 21st; admin = Administrador Web';

-- ---------------------------------------------------------------- avisos de inactividad
create table if not exists public.inactividades (
  id           bigserial primary key,
  miembro_id   bigint not null references public.miembros(id) on delete cascade,
  -- MEJORA (S13): borrar una cuenta ya no borra el historial de inactividades del miembro (antes ON DELETE CASCADE).
  autor_perfil uuid default auth.uid() references public.perfiles(id) on delete set null,
  tipo         text not null check (tipo in ('total', 'parcial')),
  motivo       text not null check (length(trim(motivo)) between 5 and 1000),
  link         text not null check (link ~* '^https://([a-z]+[.])?(discord[.]com|discordapp[.]com)/'),
  desde        date not null,
  hasta        date not null,
  creado_en    timestamptz not null default now(),
  cancelada    boolean not null default false,
  cancelada_en timestamptz,
  anulada      boolean not null default false,
  anulada_por  uuid,
  anulada_en   timestamptz,
  constraint inactividades_fechas_check check (hasta >= desde),
  constraint inactividades_maximo_check check (hasta - desde <= 120)
  -- MEJORA (B1): el mínimo de una semana ya NO es un CHECK (rompía cancelar un aviso en curso);
  -- lo controla el trigger inact_al_crear solo al crear.
);
create index if not exists inactividades_miembro on public.inactividades (miembro_id, desde desc);
create index if not exists inactividades_fechas_idx on public.inactividades (desde, hasta);   -- MEJORA: solapamientos

-- ---------------------------------------------------------------- Herramienta de ascensos
create table if not exists public.ascensos_revisiones (
  id              bigserial primary key,
  titulo          text not null default '' check (length(titulo) <= 120),
  revision        text not null check (revision in ('soldados', 'tropa')),
  informes        jsonb not null default '[]',
  resultado       jsonb not null default '[]',
  estado          text not null default 'borrador' check (estado in ('borrador', 'verificada')),
  creado_por      uuid default auth.uid() references public.perfiles(id) on delete set null,
  creado_en       timestamptz not null default now(),
  actualizado_por uuid references public.perfiles(id) on delete set null,
  actualizado_en  timestamptz not null default now(),
  verificado_por  uuid references public.perfiles(id) on delete set null,
  verificado_en   timestamptz,
  efectos_bu      jsonb   -- lo que sumó en la BU (null = todavía nada). MEJORA (S2): solo lo escribe el servidor.
);
create index if not exists ascensos_revisiones_fecha on public.ascensos_revisiones (creado_en desc);

create table if not exists public.bu_pendientes (
  id           bigserial primary key,
  revision_id  bigint not null references public.ascensos_revisiones(id) on delete cascade,
  informe      text not null default '',
  link         text not null default '',
  columna      text not null check (columna in ('misiones', 'ent_bu_part')),
  anio         int not null,
  mes          int not null check (mes between 1 and 12),
  linea        text not null default '',
  nombre       text not null default '',
  grado        text not null default '',
  alias        text not null default '',
  candidatos   bigint[] not null default '{}',
  estado       text not null default 'pendiente' check (estado in ('pendiente', 'asignado', 'descartado')),
  miembro_id   bigint,
  resuelto_por uuid references public.perfiles(id) on delete set null,
  resuelto_en  timestamptz,
  creado_en    timestamptz not null default now()
);
create index if not exists bu_pendientes_estado on public.bu_pendientes (estado);

-- ---------------------------------------------------------------- anuncios
create table if not exists public.anuncios (
  id            bigint generated always as identity primary key,
  titulo        text not null check (length(titulo) between 1 and 120),
  cuerpo        text not null default '' constraint anuncios_cuerpo_check check (length(cuerpo) <= 40000),
  autor_perfil  uuid references public.perfiles(id) on delete set null,
  autor_nombre  text not null default '',
  fijado        boolean not null default false,       -- en desuso
  creado_en     timestamptz not null default now(),
  fondo         text not null default 'carmesi' check (fondo ~ '^[a-z_]{1,20}$'),
  etiqueta      text not null default '' check (length(etiqueta) <= 30),
  bajada        text not null default '' check (length(bajada) <= 200),
  editado_en    timestamptz,
  autor_miembro bigint references public.miembros(id) on delete set null,
  foto          text
);
create index if not exists anuncios_creado_en_idx on public.anuncios (creado_en desc);

-- ---------------------------------------------------------------- marca "ya revisado" (Revisión de actividad)
create table if not exists public.revisiones_actividad (
  miembro_id   bigint not null,
  anio         int not null,
  mes          int not null check (mes between 1 and 12),
  revisado_por uuid references public.perfiles(id) on delete set null,
  revisado_en  timestamptz not null default now(),
  primary key (miembro_id, anio, mes)
);

-- ---------------------------------------------------------------- historial de cambios de nombre
create table if not exists public.cambios_nombre (
  id           bigserial primary key,
  persona_id   bigint not null,
  tropa        boolean not null default false,
  grado        text not null default '',
  anterior     text not null,
  nuevo        text not null,
  cambiado_por uuid references public.perfiles(id) on delete set null,
  cambiado_en  timestamptz not null default now()
);
create index if not exists cambios_nombre_persona on public.cambios_nombre (persona_id);
create index if not exists cambios_nombre_por on public.cambios_nombre (cambiado_por);

-- ---------------------------------------------------------------- historial de rangos (rige desde el mes siguiente)
create table if not exists public.historial_rangos (
  miembro_id bigint not null references public.miembros(id) on delete cascade,
  desde      date not null,
  grado      text not null default '',
  categoria  text not null,
  primary key (miembro_id, desde)
);

-- ---------------------------------------------------------------- logs del panel
create table if not exists public.logs (
  id        bigserial primary key,
  creado_en timestamptz not null default now(),
  perfil    uuid,
  quien     text not null default '',
  seccion   text not null,
  accion    text not null,
  detalle   text not null default ''
);
create index if not exists logs_creado_en on public.logs (creado_en desc);

-- ---------------------------------------------------------------- herramientas bloqueadas (una fila = bloqueada)
create table if not exists public.herramientas_bloqueadas (
  id            text primary key check (id in ('calendario', 'debrief', 'actividad', 'inactividad', 'bu', 'ascensos', 'nombres', 'anuncios_cmd')),
  bloqueada_por uuid default auth.uid() references public.perfiles(id) on delete set null,
  creado_en     timestamptz not null default now()
);

-- ---------------------------------------------------------------- MEJORA: restricciones nuevas (re-ejecutables)
-- MEJORA (S14): la foto de un anuncio ya no depende del proyecto original: cualquier proyecto de Supabase
-- (…supabase.co/storage/v1/object/public/anuncios/…) o una imagen propia de la web (…/img/anuncios/<nombre>.webp|jpg|png).
alter table public.anuncios drop constraint if exists anuncios_foto_check;
alter table public.anuncios add constraint anuncios_foto_check check (foto is null
  or foto ~ '^https://[a-z0-9-]{1,63}\.supabase\.co/storage/v1/object/public/anuncios/[A-Za-z0-9_./-]{1,200}$'
  or foto ~ '^https://[A-Za-z0-9.-]{1,253}(:[0-9]{1,5})?(/[A-Za-z0-9._~-]{1,80}){0,6}/img/anuncios/[a-z0-9_-]{1,60}\.(webp|jpg|png)$');

-- MEJORA (B12/S14): hora con formato válido (si no, rango_evento fallaba con un error crudo) y largos razonables.
alter table public.eventos drop constraint if exists eventos_hora_check;
alter table public.eventos add constraint eventos_hora_check
  check (hora is null or hora = '' or hora ~ '^([01]?[0-9]|2[0-3]):[0-5][0-9](:[0-5][0-9])?$');
alter table public.eventos drop constraint if exists eventos_largos_check;
alter table public.eventos add constraint eventos_largos_check
  check (length(titulo) <= 300 and length(coalesce(descripcion, '')) <= 10000 and cardinality(organizadores) <= 50);

-- MEJORA (S14): JSON sin límite de tamaño
alter table public.ascensos_revisiones drop constraint if exists ascensos_revisiones_tamano_check;
alter table public.ascensos_revisiones add constraint ascensos_revisiones_tamano_check
  check (octet_length(informes::text) <= 2000000 and octet_length(resultado::text) <= 1000000);
alter table public.reglamento drop constraint if exists reglamento_tamano_check;
alter table public.reglamento add constraint reglamento_tamano_check check (octet_length(datos::text) <= 200000);

-- =====================================================================================================================
--  2. PREDICADOS DE PERMISO (leen la fila de perfiles de auth.uid())
-- =====================================================================================================================

-- Cuenta suspendida (el Administrador Web nunca queda suspendido)
create or replace function public.cuenta_de_baja() returns boolean
language sql stable security definer set search_path = public as $$
  select coalesce((select rango < 8 and suspendida from perfiles where id = auth.uid()), false);
$$;

create or replace function public.cuenta_aprobada() returns boolean
language sql stable security definer set search_path = public as $$
  select coalesce((select estado = 'aprobada' from perfiles where id = auth.uid()), false) and not public.cuenta_de_baja();
$$;

create or replace function public.es_admin() returns boolean
language sql stable security definer set search_path = public as $$
  select coalesce((select rango >= 8 and estado = 'aprobada' from perfiles where id = auth.uid()), false);
$$;

create or replace function public.mi_rango() returns int
language sql stable security definer set search_path = public as $$
  select case when public.cuenta_aprobada() then coalesce((select rango from perfiles where id = auth.uid()), 0) else 0 end;
$$;

-- MEJORA (S4): una cuenta suspendida tampoco tiene miembro vinculado a efectos de permisos.
create or replace function public.mi_miembro_id() returns bigint
language sql stable security definer set search_path = public as $$
  select miembro_id from perfiles where id = auth.uid() and estado = 'aprobada' and not public.cuenta_de_baja();
$$;

-- MEJORA (S4/B10): "Comandancia" es un solo criterio en todo el sistema: rango web 6 o más (cuenta aprobada y no
-- suspendida). Antes miraba la categoría del miembro e ignoraba la suspensión y el rango web.
create or replace function public.es_comandante() returns boolean
language sql stable security definer set search_path = public as $$
  select public.mi_rango() >= 6;
$$;

create or replace function public.puede_editar() returns boolean
language sql stable security definer set search_path = public as $$
  select public.cuenta_aprobada() and (public.es_admin() or public.mi_rango() >= 6);
$$;

create or replace function public.puede_administrar() returns boolean
language sql stable security definer set search_path = public as $$
  select public.es_admin() or public.mi_rango() >= 7;
$$;

create or replace function public.puede_revisar() returns boolean
language sql stable security definer set search_path = public as $$
  select public.cuenta_aprobada() and (public.es_admin() or public.mi_rango() >= 6);
$$;

-- MEJORA (S7): las herramientas bloqueadas también se respetan en el servidor. true = "para mí está bloqueada"
-- (Mariscal y Administrador Web siempre las pueden usar).
create or replace function public.herramienta_bloqueada(p_id text) returns boolean
language sql stable security definer set search_path = public as $$
  select not public.puede_administrar() and exists (select 1 from herramientas_bloqueadas where id = p_id);
$$;

-- ¿Figura en la BU ese mes? (su planilla o, si todavía no se cargó, la última anterior)
create or replace function public.en_plantel_bu(p_miembro bigint, p_anio int, p_mes int) returns boolean
language sql stable security definer set search_path = public as $$
  with ult as (
    select anio, mes from registros
     where categoria = 'bu' and columna = '_plantel' and valor is not null and (anio * 100 + mes) <= p_anio * 100 + p_mes
     order by anio desc, mes desc limit 1)
  select exists (select 1 from registros r join ult on r.anio = ult.anio and r.mes = ult.mes
                  where r.categoria = 'bu' and r.columna = '_plantel' and r.valor is not null and r.miembro_id = p_miembro);
$$;

create or replace function public.soy_elite() returns boolean
language sql stable security definer set search_path = public as $$
  select coalesce((select public.es_elite(m.elite) from miembros m where m.id = public.mi_miembro_id()), false);
$$;

create or replace function public.soy_bu(p_fecha date) returns boolean
language sql stable security definer set search_path = public as $$
  select public.mi_miembro_id() is not null
     and public.en_plantel_bu(public.mi_miembro_id(), extract(year from p_fecha)::int, extract(month from p_fecha)::int);
$$;

-- Nombres: hasta SGTM, de Subteniente en adelante; de Subteniente para arriba, de Capitán en adelante
create or replace function public.puede_cambiar_nombre(p_grado text) returns boolean
language sql stable security definer set search_path = public as $$
  select public.cuenta_aprobada() and public.mi_rango()
    >= case when public.categoria_de_grado(p_grado) in ('oficiales', 'comandantes') then 5 else 4 end;
$$;

-- Calendario: Capitán en adelante edita o borra cualquier evento; quien lo cargó, solo durante 5 minutos
create or replace function public.puede_editar_evento(p_creado_por uuid, p_creado_en timestamptz) returns boolean
language sql stable security definer set search_path = public as $$
  select public.mi_rango() >= 5
      or (public.mi_rango() >= 2 and p_creado_por = auth.uid() and p_creado_en > now() - interval '5 minutes');
$$;

-- Planilla de la BU por rango: Comandancia no lleva estas columnas; Advertencias/Expulsión de oficiales solo las ve Comandancia
create or replace function public.bu_celda_acceso(p_miembro bigint, p_columna text) returns text
language sql stable security definer set search_path = public as $$
  select case
    when p_columna not in ('act_check', 'inactividad', 'advertencias', 'expulsion') then 'libre'
    when c = 'comandantes' then 'oculto'
    when p_columna in ('advertencias', 'expulsion') and c = 'oficiales' and public.mi_rango() < 6 then 'oculto'
    else 'libre' end
  from (select (select categoria from miembros where id = p_miembro) as c) x;
$$;

-- Borrar celdas: solo el Administrador Web
create or replace function public.puede_editar_registro(p_categoria text) returns boolean
language sql stable security definer set search_path = public as $$
  select public.es_admin();
$$;

-- Escribir celdas: el Administrador Web; en la BU, de Oficial en adelante las celdas rápidas no bloqueadas
create or replace function public.puede_editar_registro(p_categoria text, p_columna text, p_bloqueado boolean, p_miembro bigint)
returns boolean language sql stable security definer set search_path = public as $$
  select public.es_admin()
    or (p_categoria = 'bu' and p_columna in ('act_check', 'inactividad', 'advertencias', 'expulsion')
        and not coalesce(p_bloqueado, false) and public.mi_rango() >= 4
        and public.bu_celda_acceso(p_miembro, p_columna) = 'libre'
        and not public.herramienta_bloqueada('bu'));   -- MEJORA (S7)
$$;

-- Qué actividades puede registrar cada uno
create or replace function public.puede_tipo_actividad(p_tipo text, p_fecha date) returns boolean
language plpgsql stable security definer set search_path = public as $$
declare r int := public.mi_rango();
begin
  if r < 2 then return false; end if;
  if r >= 6 then return true; end if;
  return case p_tipo
    when 'ent_esp' then public.soy_elite()
    when 'try_esp' then public.soy_elite()
    when 'ent_21'  then r >= 3
    when 'rol_pj'  then r >= 3
    when 'minirol' then r >= 3
    when 'try_21'  then r >= 3
    when 'ent_bu'  then r >= 3 and public.soy_bu(p_fecha)
    when 'try_bu'  then r >= 4
    else false end;
end $$;

-- Qué eventos puede reclamar cada uno en el calendario
create or replace function public.puede_tipo_evento(p_tipo text, p_fecha date) returns boolean
language plpgsql stable security definer set search_path = public as $$
declare r int := public.mi_rango();
begin
  if r < 2 then return false; end if;
  if r >= 6 then return true; end if;
  return case p_tipo
    when 'Capacitación élite' then public.soy_elite()
    when 'Entrenamiento 21'   then r >= 3
    when 'Rol de PJ'          then r >= 3
    when 'Mini rol'           then r >= 3
    when 'Entrenamiento BU'   then r >= 4 or (r >= 3 and public.soy_bu(p_fecha))
    when 'Try Blackout Unit'  then r >= 4
    when 'Misión'             then r >= 4
    else false end;   -- Reunión: solo Comandante en adelante
end $$;

-- Categoría que tenía el miembro en una fecha (sin historial: la actual)
create or replace function public.categoria_en(p_miembro bigint, p_fecha date) returns text
language sql stable security definer set search_path = public as $$
  select coalesce(
    (select h.categoria from historial_rangos h where h.miembro_id = p_miembro and h.desde <= p_fecha order by h.desde desc limit 1),
    (select m.categoria from miembros m where m.id = p_miembro));
$$;

create or replace function public.nombre_miembro(p_id bigint) returns text
language sql stable security definer set search_path = public as $$
  select coalesce((select trim(coalesce(grado, '') || ' ' || nombre) from miembros where id = p_id), '#' || p_id::text);
$$;

-- MEJORA (S5): lectura pública mínima de cuentas. `perfiles` completa solo la ven la propia cuenta y
-- Mariscal/Administrador Web; para mostrar autor/avatar (Reporte de bugs, Cambios de nombre, Herramienta de ascensos)
-- cualquier cuenta aprobada lee esta vista. Corre con los permisos de su dueño (no aplica el RLS de perfiles).
create or replace view public.perfiles_publicos as
  select p.id, p.nombre, p.miembro_id, p.discord_avatar, p.creado_en
    from public.perfiles p
   where (select public.cuenta_aprobada());
comment on view public.perfiles_publicos is 'Datos mínimos de las cuentas para cualquier cuenta aprobada: id, nombre, miembro_id, discord_avatar, creado_en.';

-- =====================================================================================================================
--  3. FUNCIONES INTERNAS (no se exponen a los clientes)
-- =====================================================================================================================

-- Suma/resta en registros. Una celda bloqueada hace fallar todo (proteger_celda). 0 se guarda como null.
-- MEJORA (R6): recorre las celdas en un orden fijo para que dos operaciones concurrentes no se bloqueen mutuamente.
create or replace function public.aplicar_efectos(p_efectos jsonb, p_signo int) returns void
language plpgsql security definer set search_path = public as $$
declare e jsonb;
begin
  for e in select x from jsonb_array_elements(coalesce(p_efectos, '[]')) x
            order by x->>'categoria', (x->>'anio')::int, (x->>'mes')::int, coalesce(x->>'periodo', ''),
                     (x->>'miembro_id')::bigint, x->>'columna' loop
    insert into registros (categoria, anio, mes, periodo, miembro_id, columna, valor)
    values (e->>'categoria', (e->>'anio')::int, (e->>'mes')::int, coalesce(e->>'periodo', ''), (e->>'miembro_id')::bigint,
            e->>'columna', case when p_signo > 0 then p_signo::text else null end)
    on conflict (categoria, anio, mes, periodo, miembro_id, columna) do update
      set valor = nullif((
        case when registros.valor ~ '^-?[0-9]+(\.[0-9]+)?$' then registros.valor::numeric else 0 end + p_signo
      )::text, '0');
  end loop;
end $$;

-- Pone a alguien en la planilla de BU de un mes (si el mes todavía muestra la lista del anterior, primero la copia)
create or replace function public.bu_agregar_plantel(p_miembro bigint, p_anio int, p_mes int) returns void
language plpgsql security definer set search_path = public as $$
declare v_valor text; v_ult int; v_hoy boolean := p_anio * 100 + p_mes >= to_char(public.hoy_es(), 'YYYYMM')::int;
begin
  perform pg_advisory_xact_lock(hashtext('bu_plantel'));   -- MEJORA (R3): dos copias de lista a la vez no se mezclan
  if en_plantel_bu(p_miembro, p_anio, p_mes) then return; end if;
  if not exists (select 1 from registros where categoria = 'bu' and columna = '_plantel' and valor is not null and anio = p_anio and mes = p_mes) then
    select max(anio * 100 + mes) into v_ult from registros
     where categoria = 'bu' and columna = '_plantel' and valor is not null and anio * 100 + mes < p_anio * 100 + p_mes;
    insert into registros (categoria, anio, mes, periodo, miembro_id, columna, valor)
    select 'bu', p_anio, p_mes, '', r.miembro_id, '_plantel',
           case when v_hoy then coalesce(x.grado, '') || '/' || coalesce(x.elite, '') else r.valor end
      from registros r
      join (select id, grado, elite, activo from miembros union all select id, grado, elite, activo from tropas) x on x.id = r.miembro_id
     where r.categoria = 'bu' and r.columna = '_plantel' and r.valor is not null and r.anio * 100 + r.mes = v_ult
       and (x.activo or not v_hoy)
    on conflict (categoria, anio, mes, periodo, miembro_id, columna) do update set valor = excluded.valor;
  end if;
  select coalesce(grado, '') || '/' || coalesce(elite, '') into v_valor
    from (select id, grado, elite from miembros union all select id, grado, elite from tropas) x where id = p_miembro;
  insert into registros (categoria, anio, mes, periodo, miembro_id, columna, valor)
  values ('bu', p_anio, p_mes, '', p_miembro, '_plantel', v_valor)
  on conflict (categoria, anio, mes, periodo, miembro_id, columna) do update set valor = excluded.valor;
end $$;

-- Staff de la actividad: nombres y/o HCEU. Sin HCEU, el nombre del staff es obligatorio.
create or replace function public.limpiar_staff(p jsonb) returns jsonb
language plpgsql immutable set search_path = public as $$
declare v_staff text := trim(regexp_replace(coalesce(p->>'staff', ''), '\s+', ' ', 'g'));
  v_hceu boolean := coalesce((p->>'hceu')::boolean, false);
begin
  if length(v_staff) > 120 then raise exception 'El staff es demasiado largo.'; end if;
  if v_staff = '' and not v_hceu then raise exception 'Poné el staff (o marcá HCEU).'; end if;
  return jsonb_build_object('staff', v_staff, 'hceu', v_hceu);
end $$;

-- Resultado de las trys: { staff, hceu, pasaron: [...], no_pasaron: [...] }
create or replace function public.limpiar_resultados_try(p jsonb, p_tipo text) returns jsonb
language plpgsql set search_path = public as $$
declare k text; x jsonb; v_lista jsonb; v_vistos text[] := '{}'; v_nombre text; v_grado text; v_ds text; v_res jsonb;
begin
  v_res := public.limpiar_staff(coalesce(p, '{}'));
  foreach k in array array['pasaron', 'no_pasaron'] loop
    v_lista := '[]';
    if jsonb_typeof(p->k) = 'array' then
      for x in select * from jsonb_array_elements(p->k) loop
        v_nombre := trim(regexp_replace(coalesce(x->>'nombre', ''), '\s+', ' ', 'g'));
        v_grado := case when p_tipo = 'try_21' then 'SDO' when p_tipo = 'try_esp' then ''
                        when p_tipo = 'try_bu' and k = 'no_pasaron' then '' else trim(coalesce(x->>'grado', '')) end;
        v_ds := trim(regexp_replace(coalesce(x->>'discord', ''), '\s+', ' ', 'g'));
        if length(v_nombre) > 60 or length(v_ds) > 60 or nombre_plano(v_nombre) = '' then
          raise exception 'Hay un nombre que no es válido en el resultado de la try.';
        end if;
        if p_tipo = 'try_bu' and k = 'pasaron' and categoria_de_grado(v_grado) is null then
          raise exception 'Falta el rango de % en el resultado de la try.', v_nombre;
        end if;
        if v_ds = '' and (p_tipo = 'try_21' or (p_tipo = 'try_esp' and k = 'pasaron')) then
          raise exception 'Falta el Discord de % en el resultado de la try.', v_nombre;
        end if;
        if nombre_plano(v_nombre) = any(v_vistos) then raise exception '% está repetido en el resultado de la try.', v_nombre; end if;
        v_vistos := v_vistos || nombre_plano(v_nombre);
        v_lista := v_lista || (jsonb_build_object('nombre', v_nombre)
          || case when v_grado <> '' then jsonb_build_object('grado', v_grado) else '{}' end
          || case when v_ds <> '' then jsonb_build_object('discord', v_ds) else '{}' end);
      end loop;
    end if;
    v_res := v_res || jsonb_build_object(k, v_lista);
  end loop;
  if cardinality(v_vistos) > 80 then raise exception 'Demasiados nombres en el resultado de la try.'; end if;
  if p_tipo <> 'try_bu' and cardinality(v_vistos) = 0 then raise exception 'Poné quién ingresó o quién no.'; end if;
  if p_tipo <> 'try_bu' and cardinality(v_vistos) > 1 then
    raise exception 'Cada persona es una try aparte, con su informe. Recargá la página (Ctrl+F5) y volvé a cargarla.';
  end if;
  return v_res;
end $$;

-- Datos del resto de las actividades: staff y, salvo en el minirol (o con HCEU), los del informe
create or replace function public.limpiar_datos_actividad(p jsonb, p_tipo text) returns jsonb
language plpgsql set search_path = public as $$
declare v_res jsonb := public.limpiar_staff(coalesce(p, '{}'));
  v_lugar text := trim(regexp_replace(coalesce(p->>'lugar', ''), '\s+', ' ', 'g'));
  v_cons text := trim(coalesce(p->>'consistio', ''));
  v_obs text := trim(coalesce(p->>'observaciones', ''));
  v_vip text := trim(regexp_replace(coalesce(p->>'vip', ''), '\s+', ' ', 'g'));
  v_dur int;
begin
  if p_tipo = 'minirol' then return v_res; end if;
  if (v_res->>'hceu')::boolean and p_tipo in ('ent_21', 'ent_esp', 'ent_bu', 'rol_pj') then return v_res; end if;
  begin v_dur := (p->>'duracion')::int; exception when others then v_dur := null; end;
  if v_dur is null or v_dur not between 1 and 720 then raise exception 'Poné cuánto duró (en minutos).'; end if;
  if v_lugar = '' or length(v_lugar) > 80 then raise exception 'Poné el lugar.'; end if;
  if v_cons = '' or length(v_cons) > 2000 then raise exception 'Poné en qué consistió.'; end if;
  if length(v_obs) > 1000 then raise exception 'Las observaciones son demasiado largas.'; end if;
  if length(v_vip) > 120 then raise exception 'El ayudante VIP es demasiado largo.'; end if;
  v_res := v_res || jsonb_build_object('duracion', v_dur, 'lugar', v_lugar, 'consistio', v_cons);
  if p_tipo in ('ent_21', 'ent_bu', 'ent_esp') then
    v_res := v_res || case when v_vip <> '' then jsonb_build_object('vip', v_vip) else '{}' end
                   || case when v_obs <> '' then jsonb_build_object('observaciones', v_obs) else '{}' end;
  end if;
  return v_res;
end $$;

-- Try BU: pone en la BU a quienes pasaron (crea la tropa si hace falta). Devuelve los resultados con id/nuevo/creada
-- MEJORA (B3): …y `meses` (AAAAMM en los que realmente lo agregó), para que deshacer no lo saque de meses en los que
-- ya figuraba por otro motivo.
create or replace function public.try_bu_aplicar(p_res jsonb, p_anio int, p_mes int) returns jsonb
language plpgsql security definer set search_path = public as $$
declare x jsonb; v_lista jsonb := '[]'; v_ids bigint[]; v_id bigint; v_creada boolean; v_nuevo boolean; v_meses int[]; m record;
begin
  for x in select * from jsonb_array_elements(coalesce(p_res->'pasaron', '[]')) loop
    v_creada := false; v_meses := '{}';
    -- MEJORA (R2): dos registros simultáneos con el mismo nombre nuevo no crean dos tropas
    perform pg_advisory_xact_lock(hashtext('persona:' || nombre_plano(x->>'nombre')));
    select array_agg(id order by id) into v_ids
      from (select id, nombre, activo from miembros union all select id, nombre, activo from tropas) p
     where activo and nombre_plano(nombre) = nombre_plano(x->>'nombre');
    if cardinality(v_ids) > 1 then
      select array_agg(id order by id) into v_ids
        from (select id, grado from miembros union all select id, grado from tropas) p
       where id = any(v_ids)
         and upper(regexp_replace(coalesce(grado, ''), '[°º\s]', '', 'g')) = upper(regexp_replace(coalesce(x->>'grado', ''), '[°º\s]', '', 'g'));
      if coalesce(cardinality(v_ids), 0) <> 1 then
        raise exception 'Hay más de una persona activa llamada %: revisá que el rango sea el que tiene en la web.', x->>'nombre';
      end if;
    end if;
    v_id := v_ids[1];
    if v_id is null then
      if not coalesce(categoria_de_grado(x->>'grado') in ('soldados', 'cabos'), false) then
        raise exception '% % no está en la legión. De Sargento en adelante primero se carga en Miembros de la legión.', x->>'grado', x->>'nombre';
      end if;
      insert into tropas (nombre, grado, categoria, activo)
      values (x->>'nombre', x->>'grado', categoria_de_grado(x->>'grado'), true) returning id into v_id;
      v_creada := true;
    end if;
    v_nuevo := not en_plantel_bu(v_id, p_anio, p_mes);
    if v_nuevo then
      perform bu_agregar_plantel(v_id, p_anio, p_mes);
      v_meses := v_meses || (p_anio * 100 + p_mes);
      -- Las tropas quedan en la planilla con el rango que tenían en la try
      if exists (select 1 from tropas where id = v_id) and categoria_de_grado(x->>'grado') in ('soldados', 'cabos') then
        update registros set valor = (x->>'grado') || '/' || split_part(valor, '/', 2)
         where categoria = 'bu' and columna = '_plantel' and anio = p_anio and mes = p_mes and periodo = '' and miembro_id = v_id;
      end if;
      for m in select distinct anio, mes from registros
                where categoria = 'bu' and columna = '_plantel' and valor is not null and anio * 100 + mes > p_anio * 100 + p_mes
                order by anio, mes loop
        if not en_plantel_bu(v_id, m.anio, m.mes) then
          perform bu_agregar_plantel(v_id, m.anio, m.mes);
          v_meses := v_meses || (m.anio * 100 + m.mes);
        end if;
      end loop;
    end if;
    v_lista := v_lista || (x || jsonb_build_object('id', v_id, 'nuevo', v_nuevo, 'creada', v_creada, 'meses', to_jsonb(v_meses)));
  end loop;
  return coalesce(p_res, '{}') || jsonb_build_object('pasaron', v_lista);
end $$;

create or replace function public.try_bu_deshacer(p_res jsonb, p_anio int, p_mes int) returns void
language plpgsql security definer set search_path = public as $$
declare x jsonb; v_id bigint;
begin
  for x in select * from jsonb_array_elements(coalesce(p_res->'pasaron', '[]')) loop
    v_id := (x->>'id')::bigint;
    if v_id is null or not coalesce((x->>'nuevo')::boolean, false) then continue; end if;
    -- Si la persona ya tiene algo cargado en la BU desde entonces, se queda
    if exists (select 1 from registros where categoria = 'bu' and miembro_id = v_id and columna <> '_plantel'
                and coalesce(valor, '') <> '' and anio * 100 + mes >= p_anio * 100 + p_mes) then continue; end if;
    if jsonb_typeof(x->'meses') = 'array' then
      -- MEJORA (B3): solo los meses en los que la try lo agregó
      update registros set valor = null
       where categoria = 'bu' and columna = '_plantel' and miembro_id = v_id and periodo = ''
         and anio * 100 + mes in (select z::int from jsonb_array_elements_text(x->'meses') z);
    else
      update registros set valor = null
       where categoria = 'bu' and columna = '_plantel' and miembro_id = v_id and anio * 100 + mes >= p_anio * 100 + p_mes;
    end if;
    if coalesce((x->>'creada')::boolean, false) and not exists (select 1 from registros where miembro_id = v_id and coalesce(valor, '') <> '') then
      delete from tropas where id = v_id;
    end if;
  end loop;
end $$;

-- =====================================================================================================================
--  4. TRIGGERS
-- =====================================================================================================================

-- ---------------------------------------------------------------- auth.users → perfil nuevo
create or replace function public.crear_perfil() returns trigger
language plpgsql security definer set search_path = public as $$
declare v_primera boolean;
begin
  if coalesce(new.raw_app_meta_data->>'provider', '') <> 'discord' then
    raise exception 'Las cuentas del panel se crean solo con Discord.';
  end if;
  -- MEJORA (R1/S11): dos altas simultáneas con la base vacía ya no pueden quedar las dos como Administrador Web.
  perform pg_advisory_xact_lock(hashtext('crear_perfil_primera'));
  v_primera := not exists (select 1 from perfiles);
  insert into perfiles (id, nombre, rango, estado)
  values (
    new.id,
    coalesce(nullif(new.raw_user_meta_data->'custom_claims'->>'global_name', ''), nullif(new.raw_user_meta_data->>'full_name', ''), 'Cuenta nueva'),
    case when v_primera then 8 else 0 end,
    case when v_primera then 'aprobada' else 'datos' end
  );
  return new;
end $$;
drop trigger if exists al_registrarse on auth.users;
create trigger al_registrarse after insert on auth.users for each row execute function public.crear_perfil();

-- ---------------------------------------------------------------- perfiles
-- Rango web automático (según el rango in-game); 8 siempre es manual
create or replace function public.perfil_rango_automatico() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if new.rango >= 8 then new.rango_manual := true; end if;
  if new.miembro_id is not null and new.estado = 'aprobada' and not new.rango_manual then
    select rango_web(grado, elite) into new.rango from miembros where id = new.miembro_id;
  end if;
  return new;
end $$;

-- Al aprobar una cuenta el rango arranca automático
create or replace function public.aprobar_cuenta_reset_manual() returns trigger
language plpgsql set search_path = public as $$
begin
  if old.estado is distinct from 'aprobada' and new.estado = 'aprobada' and new.rango < 8 then new.rango_manual := false; end if;
  return new;
end $$;

-- Nadie (salvo el Administrador Web, vía suspender_cuenta) cambia la suspensión
create or replace function public.proteger_suspension() returns trigger
language plpgsql set search_path = public as $$
begin
  if (new.suspendida is distinct from old.suspendida or new.suspendida_en is distinct from old.suspendida_en
      or new.suspendida_por is distinct from old.suspendida_por)
     and not public.es_sistema() and not public.es_admin() then
    raise exception 'Solo el Administrador Web puede suspender o reactivar cuentas.';
  end if;
  return new;
end $$;

-- Reglas de los cambios directos de cuentas (Panel de administrador). Corre al final (zz_).
create or replace function public.proteger_cuentas_mariscal() returns trigger
language plpgsql set search_path = public as $$
begin
  -- MEJORA: siempre queda al menos un Administrador Web aprobado (también vale para el propio admin y para el sistema)
  if old.rango >= 8 and old.estado = 'aprobada' and (new.rango < 8 or new.estado <> 'aprobada') then
    perform pg_advisory_xact_lock(hashtext('perfiles_admin_web'));
    if not exists (select 1 from perfiles where id <> old.id and rango >= 8 and estado = 'aprobada') then
      raise exception 'Tiene que quedar al menos una cuenta con Administrador Web.';
    end if;
  end if;
  if public.es_sistema() then return new; end if;

  -- MEJORA (S6): por la API solo se cambian rango, rango_manual, miembro_id y estado. Identidad de Discord, datos
  -- declarados, aprobación, suspensión, fechas y nombre los fija el servidor (se pisan con lo que había).
  new.id := old.id; new.nombre := old.nombre; new.creado_en := old.creado_en;
  new.discord_id := old.discord_id; new.discord_usuario := old.discord_usuario; new.discord_nombre := old.discord_nombre;
  new.discord_avatar := old.discord_avatar; new.discord_vinculado_en := old.discord_vinculado_en;
  new.decl_grado := old.decl_grado; new.decl_clon := old.decl_clon; new.decl_jedi := old.decl_jedi;
  new.decl_discord := old.decl_discord; new.decl_steam := old.decl_steam;
  new.aprobado_por := old.aprobado_por; new.aprobado_en := old.aprobado_en; new.notif_vistas_en := old.notif_vistas_en;
  new.suspendida := old.suspendida; new.suspendida_en := old.suspendida_en; new.suspendida_por := old.suspendida_por;

  -- MEJORA (S6): aprobar solo con aprobar_cuenta (que valida el miembro, el rango de la Legión y el vínculo)
  if new.estado = 'aprobada' and old.estado is distinct from 'aprobada' then
    raise exception 'Las cuentas se aprueban desde Pendientes, con el botón Aprobar.';
  end if;

  if public.es_admin() then return new; end if;

  if old.id = auth.uid() and (new.rango, new.rango_manual, new.estado, new.miembro_id)
       is distinct from (old.rango, old.rango_manual, old.estado, old.miembro_id) then
    raise exception 'Tu propia cuenta solo la puede cambiar el Administrador Web.';
  end if;
  if old.rango >= 7 and old.id <> auth.uid() then
    raise exception 'Las cuentas de Mariscal o Administrador Web solo las cambia el Administrador Web.';
  end if;
  -- MEJORA: también cuando el rango 7 sale solo (al vincular la cuenta a un miembro MRL), no solo a mano
  if new.rango >= 7 and new.rango is distinct from old.rango then
    raise exception 'Solo el Administrador Web puede dar rango de Mariscal o Administrador Web.';
  end if;
  -- MEJORA: igual que borrar y suspender, un Mariscal no rechaza ni reabre cuentas aprobadas de Comandante para arriba
  if old.estado = 'aprobada' and old.rango >= 6 and new.estado is distinct from old.estado then
    raise exception 'Los mariscales solo pueden rechazar cuentas de Capitán para abajo.';
  end if;
  return new;
end $$;

drop trigger if exists perfil_rango_automatico on public.perfiles;
create trigger perfil_rango_automatico before insert or update on public.perfiles
  for each row execute function public.perfil_rango_automatico();
drop trigger if exists aa_aprobar_cuenta_reset_manual on public.perfiles;
create trigger aa_aprobar_cuenta_reset_manual before update on public.perfiles
  for each row execute function public.aprobar_cuenta_reset_manual();
drop trigger if exists proteger_suspension on public.perfiles;
create trigger proteger_suspension before update on public.perfiles
  for each row execute function public.proteger_suspension();
drop trigger if exists zz_proteger_cuentas_mariscal on public.perfiles;
create trigger zz_proteger_cuentas_mariscal before update on public.perfiles
  for each row execute function public.proteger_cuentas_mariscal();

-- ---------------------------------------------------------------- miembros y tropas
-- MEJORA: creado_en lo pone el servidor (miembros, tropas, reglamento)
create or replace function public.auditoria_creado_en() returns trigger
language plpgsql set search_path = public as $$
begin
  if public.es_sistema() then return new; end if;
  if tg_op = 'INSERT' then new.creado_en := now(); else new.creado_en := old.creado_en; end if;
  return new;
end $$;

-- Cada persona guarda los últimos 2 nombres anteriores (no se editan a mano)
create or replace function public.guardar_nombre_anterior() returns trigger
language plpgsql set search_path = public as $$
begin
  if new.nombre is distinct from old.nombre then
    new.nombres_anteriores := (array[old.nombre] || array_remove(array_remove(old.nombres_anteriores, old.nombre), new.nombre))[1:2];
  else
    new.nombres_anteriores := old.nombres_anteriores;
  end if;
  return new;
end $$;

-- Reglas de rango también para la edición directa de miembros (la categoría sale siempre del rango)
create or replace function public.proteger_grado() returns trigger
language plpgsql security invoker set search_path = public as $$
begin
  if auth.uid() is null or public.es_admin() then return new; end if;
  new.categoria := coalesce(public.categoria_de_grado(new.grado), new.categoria);
  if tg_op = 'UPDATE'
     and upper(regexp_replace(coalesce(new.grado, ''), '\s', '', 'g')) = upper(regexp_replace(coalesce(old.grado, ''), '\s', '', 'g')) then
    return new;
  end if;
  if tg_op = 'UPDATE' and old.id = public.mi_miembro_id() then
    raise exception 'No podés cambiarte el rango a vos mismo.';
  end if;
  if public.mi_rango() < 7 and (public.categoria_de_grado(new.grado) = 'comandantes'
      or (tg_op = 'UPDATE' and public.categoria_de_grado(old.grado) = 'comandantes')) then
    raise exception 'El rango de Comandante en adelante solo lo puede cambiar un Mariscal.';
  end if;
  return new;
end $$;

create or replace function public.proteger_nombre() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if auth.uid() is not null and not puede_cambiar_nombre(old.grado) then
    raise exception '%', case when categoria_de_grado(old.grado) in ('oficiales', 'comandantes')
      then 'El nombre de un oficial (Subteniente en adelante) solo lo puede cambiar un Capitán en adelante.'
      else 'Los nombres los puede cambiar un oficial (Subteniente en adelante).' end;
  end if;
  return new;
end $$;

create or replace function public.proteger_rango_staff() returns trigger
language plpgsql set search_path = public as $$
begin
  if auth.uid() is null or public.es_admin() then return new; end if;
  if (tg_op = 'INSERT' and new.rango_staff is not null)
     or (tg_op = 'UPDATE' and new.rango_staff is distinct from old.rango_staff) then
    raise exception 'El rango en el staff solo lo puede cambiar el Administrador Web.';
  end if;
  return new;
end $$;

create or replace function public.anotar_cambio_nombre() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  insert into cambios_nombre (persona_id, tropa, grado, anterior, nuevo, cambiado_por)
  values (new.id, tg_table_name = 'tropas', coalesce(new.grado, ''), coalesce(old.nombre, ''), coalesce(new.nombre, ''), auth.uid());
  return new;
end $$;

-- Un cambio de rango o categoría rige desde el mes siguiente
create or replace function public.anotar_cambio_rango() returns trigger
language plpgsql security definer set search_path = public as $$
declare v_desde date := public.primero_mes_siguiente(); v_g text; v_c text;
begin
  if new.grado is not distinct from old.grado and new.categoria is not distinct from old.categoria then return new; end if;
  if not exists (select 1 from historial_rangos where miembro_id = new.id) then
    insert into historial_rangos (miembro_id, desde, grado, categoria) values (new.id, '1900-01-01', coalesce(old.grado, ''), old.categoria);
  end if;
  select grado, categoria into v_g, v_c from historial_rangos
   where miembro_id = new.id and desde < v_desde order by desde desc limit 1;
  if v_c = new.categoria and v_g = coalesce(new.grado, '') then
    delete from historial_rangos where miembro_id = new.id and desde = v_desde;
  else
    insert into historial_rangos (miembro_id, desde, grado, categoria) values (new.id, v_desde, coalesce(new.grado, ''), new.categoria)
    on conflict (miembro_id, desde) do update set grado = excluded.grado, categoria = excluded.categoria;
  end if;
  return new;
end $$;

-- Si cambia el rango in-game o la élite, cambia el rango web de la cuenta
create or replace function public.miembro_sincronizar_cuenta() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if new.grado is distinct from old.grado or new.elite is distinct from old.elite then
    update perfiles set rango = rango_web(new.grado, new.elite)
     where miembro_id = new.id and estado = 'aprobada' and not rango_manual;
  end if;
  return new;
end $$;

-- Al borrar a alguien se borran sus registros, salvo que siga existiendo en la otra tabla
create or replace function public.borrar_registros_persona() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if not exists (select 1 from miembros where id = old.id) and not exists (select 1 from tropas where id = old.id) then
    delete from registros where miembro_id = old.id;
  end if;
  return old;
end $$;

drop trigger if exists auditoria_creado_en on public.miembros;
create trigger auditoria_creado_en before insert or update on public.miembros
  for each row execute function public.auditoria_creado_en();
drop trigger if exists guardar_nombre_anterior on public.miembros;
create trigger guardar_nombre_anterior before update on public.miembros
  for each row execute function public.guardar_nombre_anterior();
drop trigger if exists proteger_grado on public.miembros;
create trigger proteger_grado before insert or update on public.miembros
  for each row execute function public.proteger_grado();
drop trigger if exists proteger_nombre on public.miembros;
create trigger proteger_nombre before update of nombre on public.miembros
  for each row when (old.nombre is distinct from new.nombre) execute function public.proteger_nombre();
drop trigger if exists proteger_rango_staff on public.miembros;
create trigger proteger_rango_staff before insert or update on public.miembros
  for each row execute function public.proteger_rango_staff();
drop trigger if exists anotar_cambio_nombre on public.miembros;
create trigger anotar_cambio_nombre after update of nombre on public.miembros
  for each row when (old.nombre is distinct from new.nombre) execute function public.anotar_cambio_nombre();
drop trigger if exists anotar_cambio_rango on public.miembros;
create trigger anotar_cambio_rango after update of grado, categoria on public.miembros
  for each row execute function public.anotar_cambio_rango();
drop trigger if exists borrar_registros_persona on public.miembros;
create trigger borrar_registros_persona after delete on public.miembros
  for each row execute function public.borrar_registros_persona();
drop trigger if exists miembro_sincronizar_cuenta on public.miembros;
create trigger miembro_sincronizar_cuenta after update on public.miembros
  for each row execute function public.miembro_sincronizar_cuenta();

drop trigger if exists auditoria_creado_en on public.tropas;
create trigger auditoria_creado_en before insert or update on public.tropas
  for each row execute function public.auditoria_creado_en();
drop trigger if exists guardar_nombre_anterior on public.tropas;
create trigger guardar_nombre_anterior before update on public.tropas
  for each row execute function public.guardar_nombre_anterior();
drop trigger if exists proteger_nombre on public.tropas;
create trigger proteger_nombre before update of nombre on public.tropas
  for each row when (old.nombre is distinct from new.nombre) execute function public.proteger_nombre();
drop trigger if exists anotar_cambio_nombre on public.tropas;
create trigger anotar_cambio_nombre after update of nombre on public.tropas
  for each row when (old.nombre is distinct from new.nombre) execute function public.anotar_cambio_nombre();
drop trigger if exists borrar_registros_persona on public.tropas;
create trigger borrar_registros_persona after delete on public.tropas
  for each row execute function public.borrar_registros_persona();

-- ---------------------------------------------------------------- registros
-- Una celda bloqueada no puede cambiar su valor; quién y cuándo los pone el servidor
create or replace function public.proteger_celda() returns trigger
language plpgsql set search_path = public as $$
begin
  if tg_op = 'UPDATE' and old.bloqueado and new.bloqueado and new.valor is distinct from old.valor then
    raise exception 'La celda está bloqueada';
  end if;
  new.actualizado_en := now();
  new.actualizado_por := auth.uid();
  return new;
end $$;

create or replace function public.registros_persona_existe() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if not exists (select 1 from miembros where id = new.miembro_id) and not exists (select 1 from tropas where id = new.miembro_id) then
    raise exception 'No existe ese miembro ni esa tropa (id %).', new.miembro_id;
  end if;
  return new;
end $$;

drop trigger if exists proteger_celda on public.registros;
create trigger proteger_celda before insert or update on public.registros
  for each row execute function public.proteger_celda();
drop trigger if exists registros_persona_existe on public.registros;
create trigger registros_persona_existe before insert or update of miembro_id on public.registros
  for each row execute function public.registros_persona_existe();

-- ---------------------------------------------------------------- eventos
-- MEJORA (S1): quién lo cargó y cuándo los pone el servidor también al crear (antes los mandaba el cliente: se podía
-- estirar para siempre la ventana de 5 minutos o atribuirle el evento a otro). Al editar no cambian.
create or replace function public.eventos_fijar_autor() returns trigger
language plpgsql set search_path = public as $$
begin
  if tg_op = 'INSERT' then
    if not public.es_sistema() then new.creado_por := auth.uid(); new.creado_en := now(); end if;
  else
    new.creado_por := old.creado_por; new.creado_en := old.creado_en;
  end if;
  return new;
end $$;

-- Máximo 2 horas y sin superponerse con otro evento
create or replace function public.eventos_horario_valido() returns trigger
language plpgsql security definer set search_path = public as $$
declare r tsrange; otro eventos;
begin
  if tg_op = 'UPDATE' and new.fecha = old.fecha and coalesce(new.hora, '') = coalesce(old.hora, '')
     and coalesce(new.hora_fin, '') = coalesce(old.hora_fin, '') then return new; end if;
  -- MEJORA (B12): hora inválida = mensaje claro (antes, error crudo de conversión a time)
  if coalesce(new.hora, '') <> '' and new.hora !~ '^([01]?[0-9]|2[0-3]):[0-5][0-9](:[0-5][0-9])?$'
     or new.hora_fin is not null and new.hora_fin !~ '^([01]?[0-9]|2[0-3]):[0-5][0-9]$' then
    raise exception 'La hora no es válida.';
  end if;
  r := rango_evento(new.fecha, new.hora, new.hora_fin);
  if r is null then return new; end if;
  if upper(r) - lower(r) > interval '2 hours' then
    raise exception 'Una actividad puede durar como máximo 2 horas.';
  end if;
  perform pg_advisory_xact_lock(hashtext('eventos_horario'));
  select * into otro from eventos e
   where e.id is distinct from new.id and e.fecha between new.fecha - 1 and new.fecha + 1   -- MEJORA (P4): sin barrer toda la tabla
     and rango_evento(e.fecha, e.hora, e.hora_fin) && r
   order by e.fecha, e.hora limit 1;
  if otro.id is not null then
    raise exception 'Ese horario ya está reclamado por "%" (% de % a %).', otro.titulo,
      to_char(otro.fecha, 'DD/MM'), otro.hora, coalesce(otro.hora_fin, '?');
  end if;
  return new;
end $$;

-- Nada en el pasado (hora de España, 5 minutos de margen). Quien lo crea figura entre los organizadores.
create or replace function public.eventos_no_pasado() returns trigger
language plpgsql security definer set search_path = public as $$
declare v_ahora timestamp := (now() at time zone 'Europe/Madrid') - interval '5 minutes';
        v_cuando timestamp; v_m bigint;
begin
  if tg_op = 'INSERT' then
    select miembro_id into v_m from perfiles where id = auth.uid();
    if v_m is not null and not (v_m = any(coalesce(new.organizadores, '{}'))) then
      new.organizadores := array_prepend(v_m, coalesce(new.organizadores, '{}'));
    end if;
  end if;
  -- MEJORA (D 10.4.7): organizadores sin repetir y, los que se agregan, miembros activos de la legión
  -- (los que ya estaban se respetan aunque después se hayan dado de baja). El orden se conserva.
  select coalesce(array_agg(o order by k), '{}') into new.organizadores
    from (select o, min(k) k from unnest(coalesce(new.organizadores, '{}')) with ordinality u(o, k)
           where o is not null group by o) x;
  if exists (select 1 from unnest(new.organizadores) o
              where (tg_op = 'INSERT' or not (o = any(coalesce(old.organizadores, '{}'))))
                and not exists (select 1 from miembros m where m.id = o and m.activo)) then
    raise exception 'Los organizadores tienen que ser miembros activos de la legión.';
  end if;
  if tg_op = 'UPDATE' and new.fecha = old.fecha and coalesce(new.hora, '') = coalesce(old.hora, '') then return new; end if;
  if coalesce(new.hora, '') ~ '^\d{1,2}:\d{2}' then v_cuando := new.fecha + substring(new.hora from '^\d{1,2}:\d{2}')::time;
  else v_cuando := new.fecha + time '23:59'; end if;
  if v_cuando < v_ahora then raise exception 'No se pueden programar eventos en una fecha u hora que ya pasó.'; end if;
  return new;
end $$;

drop trigger if exists eventos_fijar_autor on public.eventos;
create trigger eventos_fijar_autor before insert or update on public.eventos
  for each row execute function public.eventos_fijar_autor();
drop trigger if exists eventos_horario_valido on public.eventos;
create trigger eventos_horario_valido before insert or update on public.eventos
  for each row execute function public.eventos_horario_valido();
drop trigger if exists eventos_no_pasado on public.eventos;
create trigger eventos_no_pasado before insert or update on public.eventos
  for each row execute function public.eventos_no_pasado();

-- ---------------------------------------------------------------- reglamento
-- MEJORA (D 10.4.5): una sección bloqueada no se edita ni se borra (antes solo lo controlaba el cliente).
-- Bloquear/desbloquear y moverla de lugar (orden) sí se puede.
create or replace function public.proteger_seccion_reglamento() returns trigger
language plpgsql set search_path = public as $$
begin
  if public.es_sistema() then return coalesce(new, old); end if;
  if tg_op = 'DELETE' then
    if old.bloqueado then raise exception 'La sección está bloqueada: desbloqueala para borrarla.'; end if;
    return old;
  end if;
  if old.bloqueado and new.bloqueado and new.datos is distinct from old.datos then
    raise exception 'La sección está bloqueada: desbloqueala para editarla.';
  end if;
  return new;
end $$;
drop trigger if exists proteger_seccion_reglamento on public.reglamento;
create trigger proteger_seccion_reglamento before update or delete on public.reglamento
  for each row execute function public.proteger_seccion_reglamento();

drop trigger if exists auditoria_creado_en on public.reglamento;
create trigger auditoria_creado_en before insert or update on public.reglamento
  for each row execute function public.auditoria_creado_en();

-- ---------------------------------------------------------------- Reporte de bugs
-- MEJORA: autor y fechas los pone el servidor al crear
create or replace function public.foro_tema_al_crear() returns trigger
language plpgsql set search_path = public as $$
begin
  if public.es_sistema() then return new; end if;
  new.autor := auth.uid(); new.creado_en := now(); new.editado_en := null; new.ultima_actividad := now();
  return new;
end $$;

-- Un tema solo lo edita (título/texto) su autor; fijar, solo el Administrador Web
create or replace function public.foro_proteger_tema() returns trigger
language plpgsql set search_path = public as $$
begin
  if not public.es_sistema() then
    if (new.titulo is distinct from old.titulo or new.texto is distinct from old.texto) then
      if old.autor is distinct from auth.uid() then raise exception 'Solo quien escribió el tema puede editarlo.'; end if;
      new.editado_en := now();
    else
      new.editado_en := old.editado_en;                 -- MEJORA: el cliente no lo inventa
    end if;
    if new.fijado is distinct from old.fijado and not public.es_admin() then raise exception 'Solo el Administrador Web puede fijar temas.'; end if;   -- MEJORA (D 10.4.11): nombre actual
    new.ultima_actividad := old.ultima_actividad;      -- MEJORA: la mueve solo un comentario nuevo
  end if;
  new.autor := old.autor; new.creado_en := old.creado_en;
  return new;
end $$;

-- Cada comentario nuevo sube el tema arriba de la lista
create or replace function public.foro_tocar_tema() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  update foro_temas set ultima_actividad = now() where id = new.tema_id;
  return new;
end $$;

-- MEJORA (B17): en los comentarios el autor y las fechas los pone el servidor (antes editado_en salía del reloj del
-- cliente) y la firma "Comandancia 21st"/"Administrador Web" solo la usa el Administrador Web.
create or replace function public.foro_proteger_comentario() returns trigger
language plpgsql set search_path = public as $$
begin
  if public.es_sistema() then return new; end if;
  if tg_op = 'INSERT' then
    new.autor := auth.uid(); new.creado_en := now(); new.editado_en := null;
  else
    new.autor := old.autor; new.tema_id := old.tema_id; new.creado_en := old.creado_en;
    new.editado_en := case when new.texto is distinct from old.texto then now() else old.editado_en end;
  end if;
  if new.firma is not null and new.firma is distinct from (case when tg_op = 'UPDATE' then old.firma end)
     and not public.es_admin() then
    raise exception 'Solo el Administrador Web puede firmar como Comandancia 21st o Administrador Web.';
  end if;
  return new;
end $$;

drop trigger if exists foro_tema_al_crear on public.foro_temas;
create trigger foro_tema_al_crear before insert on public.foro_temas
  for each row execute function public.foro_tema_al_crear();
drop trigger if exists foro_proteger_tema on public.foro_temas;
create trigger foro_proteger_tema before update on public.foro_temas
  for each row execute function public.foro_proteger_tema();
drop trigger if exists foro_proteger_comentario on public.foro_comentarios;
create trigger foro_proteger_comentario before insert or update on public.foro_comentarios
  for each row execute function public.foro_proteger_comentario();
drop trigger if exists foro_tocar_tema on public.foro_comentarios;
create trigger foro_tocar_tema after insert on public.foro_comentarios
  for each row execute function public.foro_tocar_tema();

-- ---------------------------------------------------------------- inactividades
-- MEJORA: al crear, autor, fecha y estado los pone el servidor; MEJORA (B1): el mínimo de una semana va acá.
create or replace function public.inact_al_crear() returns trigger
language plpgsql set search_path = public as $$
begin
  if new.hasta - new.desde < 6 then raise exception 'El mínimo es de 1 semana.'; end if;
  if public.es_sistema() then return new; end if;
  new.autor_perfil := auth.uid(); new.creado_en := now();
  new.cancelada := false; new.cancelada_en := null;
  new.anulada := false; new.anulada_por := null; new.anulada_en := null;
  return new;
end $$;

-- Al editar solo se puede cancelar (autor/Comandancia) o anular (Comandancia); el resto queda fijo.
create or replace function public.inact_proteger() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  new.miembro_id := old.miembro_id; new.autor_perfil := old.autor_perfil; new.tipo := old.tipo;
  new.motivo := old.motivo; new.link := old.link; new.desde := old.desde; new.creado_en := old.creado_en;
  if new.anulada and not old.anulada then
    if public.mi_rango() < 6 then raise exception 'Solo Comandancia puede anular un aviso de inactividad.'; end if;
    new.anulada_en := now(); new.anulada_por := auth.uid();
    new.cancelada := true; new.cancelada_en := coalesce(old.cancelada_en, now()); new.hasta := old.hasta;
    return new;
  end if;
  new.anulada := old.anulada; new.anulada_en := old.anulada_en; new.anulada_por := old.anulada_por;
  if new.cancelada and not old.cancelada then
    new.cancelada_en := now();
    -- al cancelar una inactividad en curso, termina hoy (hoy de España)
    if old.desde <= public.hoy_es() and old.hasta >= public.hoy_es() then new.hasta := public.hoy_es(); else new.hasta := old.hasta; end if;
  else
    new.hasta := old.hasta; new.cancelada_en := old.cancelada_en; new.cancelada := old.cancelada;
  end if;
  return new;
end $$;

drop trigger if exists inact_al_crear on public.inactividades;
create trigger inact_al_crear before insert on public.inactividades
  for each row execute function public.inact_al_crear();
drop trigger if exists inact_proteger on public.inactividades;
create trigger inact_proteger before update on public.inactividades
  for each row execute function public.inact_proteger();

-- ---------------------------------------------------------------- revisiones de ascenso
-- MEJORA (S2): al crear, autoría, fechas, verificación y efectos_bu los pone el servidor (efectos_bu = null).
create or replace function public.asc_al_crear() returns trigger
language plpgsql set search_path = public as $$
begin
  if public.es_sistema() then return new; end if;
  new.creado_por := auth.uid(); new.creado_en := now();
  new.actualizado_por := auth.uid(); new.actualizado_en := now();
  new.verificado_por := null; new.verificado_en := null; new.efectos_bu := null;
  return new;
end $$;

-- Una verificada solo la toca el Administrador Web (o el sistema). efectos_bu solo lo escribe el servidor.
create or replace function public.asc_proteger() returns trigger
language plpgsql set search_path = public as $$
begin
  if not public.es_sistema() then
    if old.estado = 'verificada' and not public.es_admin() then
      raise exception 'Esta revisión ya está verificada: no se puede modificar.';
    end if;
    new.efectos_bu := old.efectos_bu;                    -- MEJORA (S2)
    new.actualizado_por := auth.uid(); new.actualizado_en := now();
  end if;
  new.creado_por := old.creado_por; new.creado_en := old.creado_en;
  if new.estado = 'verificada' and old.estado = 'borrador' then
    new.verificado_por := auth.uid(); new.verificado_en := now();
  elsif new.estado = 'borrador' then
    new.verificado_por := null; new.verificado_en := null;
  else
    new.verificado_por := old.verificado_por; new.verificado_en := old.verificado_en;
  end if;
  if old.estado = 'verificada' and new.estado = 'borrador' then
    new.efectos_bu := null;   -- lo sumado se descuenta en asc_revertir_bu (AFTER)
  end if;
  return new;
end $$;

-- Al volver a "sin verificar" se descuenta lo sumado en la BU y se borran sus peticiones
create or replace function public.asc_revertir_bu() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if old.efectos_bu is not null then perform aplicar_efectos(old.efectos_bu, -1); end if;
  delete from bu_pendientes where revision_id = old.id;
  return null;
end $$;

create or replace function public.asc_al_borrar() returns trigger
language plpgsql security definer set search_path = public as $$
begin
  if old.efectos_bu is not null then perform aplicar_efectos(old.efectos_bu, -1); end if;
  return old;
end $$;

drop trigger if exists asc_al_crear on public.ascensos_revisiones;
create trigger asc_al_crear before insert on public.ascensos_revisiones
  for each row execute function public.asc_al_crear();
drop trigger if exists asc_proteger on public.ascensos_revisiones;
create trigger asc_proteger before update on public.ascensos_revisiones
  for each row execute function public.asc_proteger();
drop trigger if exists asc_revertir_bu on public.ascensos_revisiones;
create trigger asc_revertir_bu after update on public.ascensos_revisiones
  for each row when (old.estado = 'verificada' and new.estado = 'borrador') execute function public.asc_revertir_bu();
drop trigger if exists asc_al_borrar on public.ascensos_revisiones;
create trigger asc_al_borrar before delete on public.ascensos_revisiones
  for each row execute function public.asc_al_borrar();

-- ---------------------------------------------------------------- anuncios
-- Quién lo creó y la firma los pone la base; al editar no cambian.
create or replace function public.anuncio_autor() returns trigger
language plpgsql security definer set search_path = public as $$
declare v_mid bigint; v_nombre text;
begin
  if tg_op = 'INSERT' then
    new.autor_perfil := auth.uid(); new.creado_en := now(); new.editado_en := null;
  else
    new.autor_perfil := old.autor_perfil; new.creado_en := old.creado_en; new.editado_en := now();
  end if;
  new.titulo := trim(new.titulo); new.etiqueta := upper(trim(new.etiqueta)); new.bajada := trim(new.bajada);
  -- MEJORA (S9): el HTML del cuerpo se sanea en el cliente, pero la base rechaza lo peligroso igual
  -- (scripts, marcos, formularios, estilos/links externos, atributos de eventos y URLs javascript:/data:).
  if new.cuerpo ~* '<\s*/?\s*(script|iframe|frame|frameset|object|embed|applet|style|link|meta|base|form|input|button|textarea|select|svg|math)\y'
     or new.cuerpo ~* '<[^>]*\s(on[a-z]+|formaction|srcdoc)\s*='
     or new.cuerpo ~* '<[^>]*(javascript|vbscript|data)\s*:' then
    raise exception 'El anuncio tiene HTML no permitido (scripts, formularios o eventos).';
  end if;
  if new.autor_miembro is null then
    new.autor_nombre := 'Comandancia 21st';
  elsif tg_op = 'UPDATE' and new.autor_miembro is not distinct from old.autor_miembro then
    new.autor_nombre := old.autor_nombre;
  else
    select p.miembro_id, trim(coalesce(m.grado, '') || ' ' || m.nombre) into v_mid, v_nombre
      from perfiles p join miembros m on m.id = p.miembro_id where p.id = auth.uid();
    if v_mid is null then raise exception 'Tu cuenta no está vinculada a un miembro: firmá como Comandancia 21st.'; end if;
    new.autor_miembro := v_mid; new.autor_nombre := v_nombre;
  end if;
  return new;
end $$;
drop trigger if exists anuncio_autor on public.anuncios;
create trigger anuncio_autor before insert or update on public.anuncios
  for each row execute function public.anuncio_autor();

-- ---------------------------------------------------------------- herramientas bloqueadas
create or replace function public.herramientas_fijar_autor() returns trigger
language plpgsql set search_path = public as $$
begin
  if not public.es_sistema() then new.bloqueada_por := auth.uid(); new.creado_en := now(); end if;   -- MEJORA
  return new;
end $$;
drop trigger if exists herramientas_fijar_autor on public.herramientas_bloqueadas;
create trigger herramientas_fijar_autor before insert on public.herramientas_bloqueadas
  for each row execute function public.herramientas_fijar_autor();

-- ---------------------------------------------------------------- logs
create or replace function public.anotar_log() returns trigger
language plpgsql security definer set search_path = public as $$
declare v_quien text; v_sec text; v_acc text; v_det text := ''; v_cambios text[] := '{}'; k text;
  o jsonb := case when tg_op <> 'INSERT' then to_jsonb(old) end;
  n jsonb := case when tg_op <> 'DELETE' then to_jsonb(new) end;
begin
  select coalesce(nullif(trim(coalesce(m.grado, '') || ' ' || coalesce(m.nombre, '')), ''), p.nombre, '') into v_quien
    from perfiles p left join miembros m on m.id = p.miembro_id where p.id = auth.uid();
  v_quien := coalesce(nullif(v_quien, ''), case when auth.uid() is null then 'Sistema' else 'Cuenta' end);

  if tg_table_name = 'actividades' then
    v_sec := 'Actividades';
    if tg_op = 'INSERT' then v_acc := 'Registró actividad';
    elsif tg_op = 'UPDATE' and coalesce((o->>'anulada')::boolean, false) = false and coalesce((n->>'anulada')::boolean, false) then v_acc := 'Anuló actividad';
    elsif tg_op = 'DELETE' then v_acc := 'Borró actividad';
    else return null; end if;
    select coalesce((select nombre from tipos_actividad where id = coalesce(n, o)->>'tipo'), coalesce(n, o)->>'tipo')
           || ' del ' || to_char((coalesce(n, o)->>'fecha')::date, 'DD/MM/YYYY')
           || coalesce(' · ' || (select string_agg(nombre_miembro(x::bigint), ', ') from jsonb_array_elements_text(coalesce(n, o)->'participantes') x), '')
      into v_det;

  elsif tg_table_name = 'miembros' then
    v_sec := 'Miembros';
    if tg_op = 'INSERT' then v_acc := 'Agregó miembro'; v_det := trim(coalesce(n->>'grado', '') || ' ' || (n->>'nombre'));
    elsif tg_op = 'DELETE' then v_acc := 'Eliminó miembro'; v_det := trim(coalesce(o->>'grado', '') || ' ' || (o->>'nombre'));
    else
      foreach k in array array['grado', 'nombre', 'categoria', 'elite', 'nombre_iconico', 'nombre_jedi', 'numero_clon', 'discord_id', 'rango_staff', 'notas'] loop
        if (o->>k) is distinct from (n->>k) then
          v_cambios := v_cambios || (k || ': ' || coalesce(nullif(o->>k, ''), '—') || ' → ' || coalesce(nullif(n->>k, ''), '—'));
        end if;
      end loop;
      if (o->>'activo') is distinct from (n->>'activo') then
        v_cambios := v_cambios || case when (n->>'activo')::boolean then 'reincorporado' else 'dado de baja' end;
      end if;
      if cardinality(v_cambios) = 0 then return null; end if;
      v_acc := case when (o->>'grado') is distinct from (n->>'grado') then 'Cambió rango'
                    when (o->>'activo') is distinct from (n->>'activo') then case when (n->>'activo')::boolean then 'Reincorporó miembro' else 'Dio de baja' end
                    else 'Editó miembro' end;
      v_det := trim(coalesce(o->>'grado', '') || ' ' || (o->>'nombre')) || ' · ' || array_to_string(v_cambios, ' · ');
    end if;

  elsif tg_table_name = 'eventos' then
    v_sec := 'Calendario';
    v_acc := case tg_op when 'INSERT' then 'Programó evento' when 'UPDATE' then 'Editó evento' else 'Borró evento' end;
    v_det := coalesce(coalesce(n, o)->>'tipo', '') || ' · "' || coalesce(coalesce(n, o)->>'titulo', '') || '" · '
             || to_char((coalesce(n, o)->>'fecha')::date, 'DD/MM/YYYY') || coalesce(' ' || nullif(coalesce(n, o)->>'hora', ''), '');

  elsif tg_table_name = 'inactividades' then
    v_sec := 'Inactividades';
    if tg_op = 'INSERT' then v_acc := 'Informó inactividad';
    elsif tg_op = 'DELETE' then v_acc := 'Borró inactividad';
    elsif coalesce((o->>'anulada')::boolean, false) = false and coalesce((n->>'anulada')::boolean, false) then v_acc := 'Anuló inactividad';
    elsif coalesce((o->>'cancelada')::boolean, false) = false and coalesce((n->>'cancelada')::boolean, false) then v_acc := 'Canceló inactividad';
    else v_acc := 'Editó inactividad'; end if;
    v_det := nombre_miembro((coalesce(n, o)->>'miembro_id')::bigint) || ' · ' || to_char((coalesce(n, o)->>'desde')::date, 'DD/MM')
             || ' al ' || to_char((coalesce(n, o)->>'hasta')::date, 'DD/MM/YYYY');

  elsif tg_table_name = 'perfiles' then
    v_sec := 'Cuentas';
    if tg_op = 'INSERT' then v_acc := 'Cuenta creada'; v_det := coalesce(n->>'nombre', '');
    elsif tg_op = 'DELETE' then v_acc := 'Cuenta borrada'; v_det := coalesce(o->>'nombre', '');
    else
      if (o->>'estado') is distinct from (n->>'estado') then v_cambios := v_cambios || ('estado: ' || coalesce(o->>'estado', '—') || ' → ' || coalesce(n->>'estado', '—')); end if;
      if (o->>'rango') is distinct from (n->>'rango') then v_cambios := v_cambios || ('rango web: ' || coalesce(o->>'rango', '—') || ' → ' || coalesce(n->>'rango', '—')); end if;
      if (o->>'miembro_id') is distinct from (n->>'miembro_id') then
        v_cambios := v_cambios || ('vinculada a ' || case when n->>'miembro_id' is null then '—' else nombre_miembro((n->>'miembro_id')::bigint) end);
      end if;
      if (o->>'suspendida') is distinct from (n->>'suspendida') then
        v_cambios := v_cambios || case when (n->>'suspendida')::boolean then 'suspendida' else 'reactivada' end;
      end if;
      if cardinality(v_cambios) = 0 then return null; end if;
      v_acc := 'Cambió una cuenta'; v_det := coalesce(n->>'nombre', '') || ' · ' || array_to_string(v_cambios, ' · ');
    end if;

  elsif tg_table_name = 'anuncios' then
    v_sec := 'Anuncios';
    v_acc := case tg_op when 'INSERT' then 'Publicó anuncio' when 'UPDATE' then 'Editó anuncio' else 'Borró anuncio' end;
    v_det := '"' || coalesce(coalesce(n, o)->>'titulo', '') || '"';

  elsif tg_table_name = 'reglamento' then
    v_sec := 'Reglamento';
    v_acc := case tg_op when 'INSERT' then 'Agregó al reglamento' when 'UPDATE' then 'Editó el reglamento' else 'Borró del reglamento' end;
    v_det := coalesce(nullif(coalesce(n, o)->'datos'->>'titulo', ''), 'Sección ' || (coalesce(n, o)->>'id'));

  else return null; end if;

  insert into logs (perfil, quien, seccion, accion, detalle) values (auth.uid(), v_quien, v_sec, v_acc, left(v_det, 1000));
  return null;
end $$;

create or replace function public.anotar_log_herramientas() returns trigger
language plpgsql security definer set search_path = public as $$
declare v_quien text; v_id text := coalesce(new.id, old.id);
  v_nombre text := case v_id when 'calendario' then 'Calendario' when 'debrief' then 'Herramienta de Debrief'
    when 'actividad' then 'Registrar actividad' when 'inactividad' then 'Informar inactividad' when 'bu' then 'Blackout Unit'
    when 'ascensos' then 'Herramienta de ascensos' when 'nombres' then 'Cambios de nombre' when 'anuncios_cmd' then 'Creador de anuncios' else v_id end;
begin
  select coalesce(nullif(trim(coalesce(m.grado, '') || ' ' || coalesce(m.nombre, '')), ''), p.nombre, '') into v_quien
    from perfiles p left join miembros m on m.id = p.miembro_id where p.id = auth.uid();
  v_quien := coalesce(nullif(v_quien, ''), case when auth.uid() is null then 'Sistema' else 'Cuenta' end);
  insert into logs (perfil, quien, seccion, accion, detalle)
    values (auth.uid(), v_quien, 'Herramientas', case tg_op when 'INSERT' then 'Bloqueó herramienta' else 'Desbloqueó herramienta' end, v_nombre);
  return null;
end $$;

do $$
declare t text;
begin
  foreach t in array array['actividades', 'miembros', 'eventos', 'inactividades', 'perfiles', 'anuncios', 'reglamento'] loop
    execute format('drop trigger if exists anotar_log on public.%I', t);
    execute format('create trigger anotar_log after insert or update or delete on public.%I for each row execute function public.anotar_log()', t);
  end loop;
end $$;
drop trigger if exists anotar_log on public.herramientas_bloqueadas;
create trigger anotar_log after insert or delete on public.herramientas_bloqueadas
  for each row execute function public.anotar_log_herramientas();

-- ---------------------------------------------------------------- enlaces de Discord de los formatos (ajustes, clave 'enlaces')
create or replace function public.validar_enlaces() returns trigger
language plpgsql security definer set search_path = public as $$
declare v_quien text; k text; v text; v_cambios text[] := '{}';
begin
  if new.clave is distinct from old.clave then raise exception 'No se puede cambiar la clave de un ajuste.'; end if;
  if new.clave <> 'enlaces' or new.valor is not distinct from old.valor then return new; end if;
  if jsonb_typeof(new.valor) is distinct from 'object' then raise exception 'Enlaces inválidos.'; end if;
  for k in select jsonb_object_keys(new.valor) loop
    v := new.valor->>k;
    if jsonb_typeof(new.valor->k) <> 'string' then raise exception 'Enlaces inválidos.'; end if;
    if k = 'emoji' then
      if length(v) > 80 or v ~ '[\n\r]' then raise exception 'El emoji es demasiado largo.'; end if;
    elsif k not in ('trys', 'entrenamientos', 'rol_pj', 'debrief', 'faltantes', 'inactividad') then
      raise exception 'Enlace desconocido: %', left(k, 40);
    elsif v !~ '^https://(ptb\.|canary\.)?(discord|discordapp)\.com/channels/[0-9]{15,22}/[0-9]{15,22}$' then
      raise exception 'Tiene que ser el enlace de un canal de Discord (https://discord.com/channels/...).';
    end if;
  end loop;
  foreach k in array array['trys', 'entrenamientos', 'rol_pj', 'debrief', 'faltantes', 'inactividad', 'emoji'] loop
    if (old.valor->>k) is distinct from (new.valor->>k) then v_cambios := v_cambios || (k || ': ' || coalesce(new.valor->>k, '—')); end if;
  end loop;
  select coalesce(nullif(trim(coalesce(m.grado, '') || ' ' || coalesce(m.nombre, '')), ''), p.nombre, '') into v_quien
    from perfiles p left join miembros m on m.id = p.miembro_id where p.id = auth.uid();
  v_quien := coalesce(nullif(v_quien, ''), case when auth.uid() is null then 'Sistema' else 'Cuenta' end);
  insert into logs (perfil, quien, seccion, accion, detalle)
    values (auth.uid(), v_quien, 'Herramientas', 'Cambió enlaces de Discord', left(array_to_string(v_cambios, ' · '), 1000));
  return new;
end $$;
drop trigger if exists validar_enlaces on public.ajustes;
create trigger validar_enlaces before update on public.ajustes
  for each row execute function public.validar_enlaces();

-- =====================================================================================================================
--  5. RPC (las llama el cliente con POST /rest/v1/rpc/<nombre>)
-- =====================================================================================================================

-- ---------------------------------------------------------------- cuentas
-- Toma el Discord que guardó Supabase al autorizar (no lo que escribe el usuario) y borra mail y contraseña.
create or replace function public.vincular_discord() returns public.perfiles
language plpgsql security definer set search_path = public, auth as $$
declare i auth.identities; v perfiles; v_usuario text;
begin
  if auth.uid() is null then raise exception 'No hay sesión iniciada.'; end if;
  select * into i from auth.identities where user_id = auth.uid() and provider = 'discord' order by created_at desc limit 1;
  if not found then raise exception 'Todavía no vinculaste tu Discord.'; end if;
  v_usuario := coalesce(nullif(i.identity_data->>'full_name', ''), split_part(i.identity_data->>'name', '#', 1));
  if exists (select 1 from perfiles where discord_id = i.provider_id and id <> auth.uid()) then
    raise exception 'Ese Discord ya está vinculado a otra cuenta del panel.';
  end if;
  update perfiles set
    discord_id = i.provider_id,
    discord_usuario = v_usuario,
    discord_nombre = nullif(coalesce(i.identity_data->'custom_claims'->>'global_name', ''), ''),
    discord_avatar = nullif(coalesce(i.identity_data->>'avatar_url', i.identity_data->>'picture', ''), ''),
    discord_vinculado_en = coalesce(discord_vinculado_en, now()),
    decl_discord = coalesce(v_usuario, decl_discord)
  where id = auth.uid() returning * into v;
  delete from auth.identities where user_id = auth.uid() and provider = 'email';
  update auth.users set email = null, encrypted_password = null, email_confirmed_at = null where id = auth.uid();
  return v;
end $$;

create or replace function public.completar_datos_cuenta(p_grado text, p_clon text, p_jedi text, p_steam text)
returns public.perfiles language plpgsql security definer set search_path = public as $$
declare v perfiles;
begin
  select * into v from perfiles where id = auth.uid() for update;
  if not found then raise exception 'No hay sesión iniciada.'; end if;
  if v.discord_id is null then raise exception 'Primero vinculá tu Discord.'; end if;
  if v.estado not in ('datos', 'pendiente') then raise exception 'Tu cuenta ya fue revisada por un administrador.'; end if;
  if coalesce(trim(p_grado), '') = '' then raise exception 'Elegí tu rango in-game.'; end if;
  if length(trim(coalesce(p_clon, ''))) not between 2 and 60 then raise exception 'Escribí tu nombre de clon (2 a 60 caracteres).'; end if;
  if length(trim(coalesce(p_jedi, ''))) > 60 then raise exception 'El nombre Jedi es demasiado largo.'; end if;
  if steam_a64(p_steam) is null then raise exception 'El Steam ID no es válido. Poné el STEAM_0:X:XXXXX o el SteamID64 (7656119…).'; end if;
  update perfiles set decl_grado = trim(p_grado), decl_clon = trim(p_clon), decl_jedi = nullif(trim(p_jedi), ''),
                      decl_steam = upper(trim(p_steam)),
                      decl_discord = coalesce(v.discord_usuario, v.decl_discord), estado = 'pendiente'
   where id = auth.uid() returning * into v;
  return v;
end $$;

-- Aprobar: en un paso crea (o pasa de tropa a Legión) al miembro, lo vincula y le da su rango.
-- p_miembro: null = miembro nuevo con los datos declarados; id de un miembro o de una tropa.
create or replace function public.aprobar_cuenta(p_perfil uuid, p_miembro bigint, p_grado text, p_elite text)
returns public.perfiles language plpgsql security definer set search_path = public as $$
declare v perfiles; v_id bigint; v_grado text := upper(trim(coalesce(p_grado, ''))); v_elite text := coalesce(nullif(trim(p_elite), ''), '');
        v_s64 text; v_sid text;
begin
  if not public.puede_administrar() then raise exception 'No tenés permiso para hacer esto.'; end if;
  select * into v from perfiles where id = p_perfil for update;
  if not found then raise exception 'No existe esa cuenta.'; end if;
  if v.estado <> 'pendiente' then raise exception 'Esa cuenta no está pendiente de aprobación.'; end if;
  if categoria_de_grado(v_grado) is null then raise exception 'Elegí el rango en la legión.'; end if;
  if v_elite <> '' and not es_elite(v_elite) then raise exception 'Élite no válida.'; end if;
  -- MEJORA (S6): un Mariscal no crea cuentas de Mariscal aprobando (antes era la vía para saltarse esa regla)
  if not public.es_admin() and rango_web(v_grado, v_elite) >= 7 then
    raise exception 'Solo el Administrador Web puede dar rango de Mariscal o Administrador Web.';
  end if;
  v_s64 := steam_a64(v.decl_steam); v_sid := steam_desde64(v_s64);

  if p_miembro is null then
    if coalesce(trim(v.decl_clon), '') = '' then raise exception 'La cuenta no declaró su nombre de clon.'; end if;
    insert into miembros (nombre, grado, categoria, nombre_jedi, discord_id, elite, activo)
    values (trim(v.decl_clon), v_grado, categoria_de_grado(v_grado), coalesce(v.decl_jedi, ''), coalesce(v.decl_discord, ''), v_elite, true)
    returning id into v_id;
  elsif exists (select 1 from tropas where id = p_miembro) then
    -- MEJORA (B7): columnas explícitas (antes SELECT * dependía del orden físico de las columnas)
    insert into miembros (id, nombre, categoria, grado, numero_clon, nombre_jedi, nombre_iconico, steam_id, steam_id64, job,
                          discord_id, elite, fecha_rango, fecha_ingreso, notas, activo, creado_en, orden, modelo, nombres_anteriores)
    overriding system value
    select id, nombre, categoria, grado, numero_clon, nombre_jedi, nombre_iconico, steam_id, steam_id64, job,
           discord_id, elite, fecha_rango, fecha_ingreso, notas, activo, creado_en, orden, modelo, nombres_anteriores
      from tropas where id = p_miembro;
    delete from tropas where id = p_miembro;
    v_id := p_miembro;
  elsif exists (select 1 from miembros where id = p_miembro) then
    v_id := p_miembro;
  else
    raise exception 'No existe ese miembro.';
  end if;

  if exists (select 1 from perfiles where miembro_id = v_id and id <> p_perfil) then
    raise exception 'Ese miembro ya está vinculado a otra cuenta.';
  end if;

  update miembros set grado = v_grado, categoria = categoria_de_grado(v_grado), activo = true,
         elite = case when v_elite <> '' then v_elite else elite end,
         discord_id  = case when coalesce(discord_id, '') = ''  then coalesce(v.decl_discord, '') else discord_id end,
         nombre_jedi = case when coalesce(nombre_jedi, '') = '' then coalesce(v.decl_jedi, '')    else nombre_jedi end,
         steam_id    = case when coalesce(steam_id, '') = ''    then coalesce(v_sid, '')          else steam_id end,
         steam_id64  = case when coalesce(steam_id64, '') = ''  then coalesce(v_s64, '')          else steam_id64 end
   where id = v_id;
  if not exists (select 1 from miembros where id = v_id and es_de_legion(grado, elite)) then
    raise exception 'Solo se aprueban cuentas de élites o de Sargento para arriba.';
  end if;

  update perfiles set estado = 'aprobada', miembro_id = v_id, rango = 1, aprobado_por = auth.uid(), aprobado_en = now()
   where id = p_perfil returning * into v;
  return v;
end $$;

-- Borrar una cuenta. El miembro de la legión no se borra: queda sin cuenta.
create or replace function public.borrar_cuenta(p_perfil uuid) returns void
language plpgsql security definer set search_path = public, auth as $$
declare v perfiles;
begin
  if not public.puede_administrar() then raise exception 'No tenés permiso para hacer esto.'; end if;
  if p_perfil = auth.uid() then raise exception 'No podés borrar tu propia cuenta.'; end if;
  select * into v from perfiles where id = p_perfil;
  if not found then raise exception 'La cuenta no existe.'; end if;
  if not public.es_admin() and coalesce(v.estado, 'aprobada') = 'aprobada' and v.rango >= 6 then
    raise exception 'Los mariscales solo pueden borrar cuentas de Capitán para abajo.';
  end if;
  if v.rango >= 8 and (select count(*) from perfiles where rango >= 8 and estado = 'aprobada') <= 1 then
    raise exception 'Tiene que quedar al menos una cuenta con Administrador Web.';
  end if;
  delete from auth.users where id = p_perfil;   -- el perfil se borra en cascada
end $$;

create or replace function public.suspender_cuenta(p_perfil uuid, p_suspender boolean) returns void
language plpgsql security definer set search_path = public as $$
declare v_rango int;
begin
  if not public.puede_administrar() then raise exception 'No tenés permiso para suspender cuentas.'; end if;
  if p_perfil = auth.uid() then raise exception 'No podés suspender tu propia cuenta.'; end if;
  select rango into v_rango from perfiles where id = p_perfil;
  if not found then raise exception 'La cuenta no existe.'; end if;
  if v_rango >= 8 and p_suspender then raise exception 'No se puede suspender a un Administrador Web.'; end if;
  if not public.es_admin() and v_rango >= 6 then
    raise exception 'Los mariscales solo pueden suspender o reactivar cuentas de Capitán para abajo.';
  end if;
  update perfiles set suspendida = coalesce(p_suspender, false),
    suspendida_en = case when p_suspender then now() end,
    suspendida_por = case when p_suspender then auth.uid() end
  where id = p_perfil;
end $$;

create or replace function public.marcar_notificaciones_vistas() returns timestamptz
language sql security definer set search_path = public as $$
  update perfiles set notif_vistas_en = now() where id = auth.uid() returning notif_vistas_en;
$$;

-- ---------------------------------------------------------------- miembros, tropas y nombres
-- Recibe [{ "id": 1, "orden": 10 }, ...]. Solo el Administrador Web.
create or replace function public.ordenar_miembros(p_orden jsonb) returns void
language plpgsql security definer set search_path = public as $$
begin
  if not es_admin() then raise exception 'Solo el Administrador Web puede cambiar el orden.'; end if;   -- MEJORA (D 10.4.11)
  update miembros m set orden = (x->>'orden')::int
    from jsonb_array_elements(coalesce(p_orden, '[]')) x
   where m.id = (x->>'id')::bigint;
end $$;

-- MEJORA (pedido de la vista Reglamento): reordenar en una sola transacción. p_orden = ids en el orden deseado; quedan
-- con orden 1..n. Las secciones que no vinieron en la lista van después, en el orden que tenían. Comandante en adelante.
create or replace function public.ordenar_reglamento(p_orden bigint[]) returns void
language plpgsql security definer set search_path = public as $$
declare v_n int := coalesce(cardinality(p_orden), 0);
begin
  if not public.puede_editar() then raise exception 'No tenés permiso para hacer esto.'; end if;
  if v_n = 0 then return; end if;
  if v_n > 500 or (select count(distinct x) from unnest(p_orden) x) <> v_n or array_position(p_orden, null) is not null then
    raise exception 'El orden del reglamento no es válido.';
  end if;
  perform 1 from reglamento order by id for update;
  with pedido as (
    select x.id, x.k from unnest(p_orden) with ordinality x(id, k)
  ),
  nuevo as (
    select r.id, row_number() over (order by p.k nulls last, r.orden, r.id) n
      from reglamento r left join pedido p on p.id = r.id
  )
  update reglamento r set orden = nuevo.n from nuevo where nuevo.id = r.id and r.orden is distinct from nuevo.n;
end $$;

create or replace function public.elegir_modelo(p_modelo text) returns void
language plpgsql security definer set search_path = public as $$
declare v_miembro bigint;
begin
  if not cuenta_aprobada() then raise exception 'Tu cuenta todavía no está aprobada.'; end if;
  select miembro_id into v_miembro from perfiles where id = auth.uid();
  if v_miembro is null then raise exception 'Tu cuenta no está vinculada a un miembro de la legión.'; end if;
  if p_modelo is not null and p_modelo not in ('iconico', 'bu', 'gm') then raise exception 'Modelo no válido.'; end if;
  update miembros set modelo = p_modelo where id = v_miembro;
end $$;

create or replace function public.cambiar_grado_miembro(p_miembro bigint, p_grado text) returns public.miembros
language plpgsql security definer set search_path = public as $$
declare yo perfiles; m miembros; g text := trim(coalesce(p_grado, '')); r miembros;
begin
  select * into yo from perfiles where id = auth.uid() and estado = 'aprobada';
  if yo.id is null or not cuenta_aprobada() then raise exception 'Tu cuenta no está habilitada.'; end if;
  if yo.rango < 6 then raise exception 'Solo los Comandantes en adelante pueden cambiar rangos.'; end if;
  select * into m from miembros where id = p_miembro for update;
  if m.id is null then raise exception 'Ese miembro no existe.'; end if;
  if categoria_de_grado(g) is null then raise exception 'Rango desconocido: %', g; end if;
  if not es_de_legion(g, m.elite) then
    raise exception 'Con ese rango dejaría de ser miembro de la legión (solo de Sargento en adelante, o élites).';
  end if;
  if m.id = yo.miembro_id and yo.rango < 8 then raise exception 'No podés cambiarte el rango a vos mismo.'; end if;
  if yo.rango < 7 and (categoria_de_grado(m.grado) = 'comandantes' or categoria_de_grado(g) = 'comandantes') then
    raise exception 'El rango de Comandante en adelante solo lo puede cambiar un Mariscal.';
  end if;
  if upper(regexp_replace(g, '\s', '', 'g')) = upper(regexp_replace(coalesce(m.grado, ''), '\s', '', 'g')) then return m; end if;
  update miembros set grado = g, categoria = categoria_de_grado(g), fecha_rango = public.hoy_es()
   where id = m.id returning * into r;
  return r;
end $$;

-- Cambia el nombre de un miembro de la Legión o de una tropa (el permiso lo controla el trigger proteger_nombre)
create or replace function public.cambiar_nombre(p_persona bigint, p_nombre text) returns void
language plpgsql security definer set search_path = public as $$
declare v text := trim(regexp_replace(coalesce(p_nombre, ''), '\s+', ' ', 'g'));
begin
  if auth.uid() is null then raise exception 'Tu cuenta no está habilitada.'; end if;
  if public.herramienta_bloqueada('nombres') then raise exception 'Esta herramienta todavía no está habilitada para su uso.'; end if;   -- MEJORA (S7)
  if v = '' or length(v) > 60 then raise exception 'El nombre no es válido.'; end if;
  update miembros set nombre = v where id = p_persona;
  if not found then
    update tropas set nombre = v where id = p_persona;
    if not found then raise exception 'No existe esa persona.'; end if;
  end if;
end $$;

-- "Borrar miembro" = BAJA desde el mes siguiente (hora de España); conserva el historial
create or replace function public.dar_baja_miembro(p_miembro bigint, p_baja boolean) returns date
language plpgsql security definer set search_path = public as $$
declare v_desde date;
begin
  if not public.puede_editar() then raise exception 'No tenés permisos para dar de baja miembros.'; end if;
  if p_baja then
    v_desde := (date_trunc('month', now() at time zone 'Europe/Madrid') + interval '1 month')::date;
    update miembros set activo = false, baja_en = now(), baja_desde = v_desde where id = p_miembro;
  else
    update miembros set activo = true, baja_en = null, baja_desde = null where id = p_miembro;
  end if;
  if not found then raise exception 'No existe ese miembro.'; end if;
  return v_desde;
end $$;

create or replace function public.miembros_con_cuenta() returns setof bigint
language sql stable security definer set search_path = public as $$
  select distinct miembro_id from perfiles where miembro_id is not null and estado = 'aprobada' and public.puede_editar();
$$;

create or replace function public.hora_servidor() returns timestamptz
language sql stable set search_path = public as $$ select clock_timestamp() $$;

-- ---------------------------------------------------------------- planillas
-- Diferencia entre las planillas y lo que sumaron las actividades (lo que se corrigió a mano), por miembro y tipo.
create or replace function public.ajustes_planilla(p_anio int, p_mes int)
returns table (miembro_id bigint, tipo text, ajuste int)
language plpgsql stable security definer set search_path = public as $$
begin
  if public.mi_rango() < 2 or p_mes is null or p_mes not between 1 and 12 or p_anio is null then return; end if;
  return query
  with efe as (
    select e.tipo, e.registro, e.columna from tipos_actividad_efectos e
     where e.rol <> 'ayudante' and e.tipo in ('try_bu', 'ent_bu', 'ent_21', 'ent_esp', 'rol_pj', 'minirol')
  ),
  celdas as (
    select r.miembro_id mid, r.categoria cat, r.columna col,
           sum(case when r.valor ~ '^\s*-?\d+([.,]\d+)?\s*$' then round(replace(trim(r.valor), ',', '.')::numeric) else 0 end)::int v
      from registros r join efe on efe.registro = r.categoria and efe.columna = r.columna
     where r.anio = p_anio and r.mes = p_mes and coalesce(r.periodo, '') = ''
     group by 1, 2, 3
  ),
  pred as (
    select (x->>'miembro_id')::bigint mid, x->>'categoria' cat, x->>'columna' col, count(*)::int n
      from actividades a cross join lateral jsonb_array_elements(coalesce(a.efectos, '[]')) x
     where not coalesce(a.anulada, false) and not coalesce(a.rechazada, false)
       -- MEJORA (P3): los efectos salen de la fecha de la actividad: no hace falta recorrer toda la historia
       and a.fecha >= make_date(p_anio, p_mes, 1) and a.fecha < (make_date(p_anio, p_mes, 1) + interval '1 month')::date
       and (x->>'anio')::int = p_anio and (x->>'mes')::int = p_mes
     group by 1, 2, 3
  ),
  dif as (
    select coalesce(c.mid, p.mid) mid, efe.tipo, coalesce(c.v, 0) - coalesce(p.n, 0) d
      from celdas c full join pred p on p.mid = c.mid and p.cat = c.cat and p.col = c.col
      join efe on efe.registro = coalesce(c.cat, p.cat) and efe.columna = coalesce(c.col, p.col)
  )
  select distinct on (dif.mid, dif.tipo) dif.mid, dif.tipo, dif.d
    from dif where dif.d <> 0
   order by dif.mid, dif.tipo, abs(dif.d) desc;
end $$;

-- ---------------------------------------------------------------- Herramienta de ascensos → BU
-- Suma en la BU lo que sale de una revisión verificada (una sola vez). p_efectos: [{miembro_id, anio, mes, columna}]
-- MEJORA (S3): ya no se confía en lo que calcula el cliente. Solo se suma si: la columna es misiones/ent_bu_part, el mes
-- no es futuro, la persona figura en la BU ese mes, la persona aparece nombrada (nombre, icónico, Jedi, nombres
-- anteriores o un nombre viejo confirmado en `resultado[].era`) en el texto de algún informe de la revisión, y a cada
-- persona se le suma como mucho una vez por informe en el que aparece. Lo que no cumple se descarta en silencio.
create or replace function public.aplicar_bu_revision(p_revision bigint, p_efectos jsonb, p_pendientes jsonb)
returns integer language plpgsql security definer set search_path = public as $$
declare v ascensos_revisiones; v_ef jsonb; v_tope int := to_char(public.hoy_es(), 'YYYYMM')::int;
begin
  if not cuenta_aprobada() or mi_rango() < 4 then raise exception 'No tenés permiso para hacer esto.'; end if;
  if public.herramienta_bloqueada('ascensos') then raise exception 'Esta herramienta todavía no está habilitada para su uso.'; end if;
  select * into v from ascensos_revisiones where id = p_revision for update;
  if not found then raise exception 'No existe esa revisión.'; end if;
  if v.estado <> 'verificada' then raise exception 'La revisión todavía no está verificada.'; end if;
  if v.efectos_bu is not null then return 0; end if;
  if jsonb_typeof(coalesce(p_efectos, '[]')) <> 'array' or jsonb_typeof(coalesce(p_pendientes, '[]')) <> 'array'
     or jsonb_array_length(coalesce(p_efectos, '[]')) > 3000 or jsonb_array_length(coalesce(p_pendientes, '[]')) > 1000 then
    raise exception 'Los datos de la BU no son válidos.';
  end if;

  with inf as (       -- texto "plano" de cada informe
    select i.ord, public.nombre_plano(i.x->>'texto') t
      from jsonb_array_elements(case when jsonb_typeof(v.informes) = 'array' then v.informes else '[]'::jsonb end)
           with ordinality i(x, ord)
  ),
  era as (            -- nombres viejos confirmados en la revisión: resultado[].era[] = { n, id }
    select (y->>'id')::bigint id, public.nombre_plano(y->>'n') a
      from jsonb_array_elements(case when jsonb_typeof(v.resultado) = 'array' then v.resultado else '[]'::jsonb end) r(x)
      cross join lateral jsonb_array_elements(case when jsonb_typeof(r.x->'era') = 'array' then r.x->'era' else '[]'::jsonb end) e(y)
     where (y->>'id') ~ '^[0-9]{1,18}$'
  ),
  pedidos as (       -- casts protegidos con CASE: el planificador puede evaluar los filtros en cualquier orden
    select case when (e->>'miembro_id') ~ '^[0-9]{1,18}$' then (e->>'miembro_id')::bigint end mid,
           case when (e->>'anio') ~ '^[0-9]{4}$' then (e->>'anio')::int end anio,
           case when (e->>'mes') ~ '^[0-9]{1,2}$' then (e->>'mes')::int end mes,
           e->>'columna' col, q.o
      from jsonb_array_elements(coalesce(p_efectos, '[]')) with ordinality q(e, o)
     where jsonb_typeof(e) = 'object'
  ),
  validos as materialized (
    select p.* from pedidos p
     where p.col in ('misiones', 'ent_bu_part') and p.mid is not null and p.anio is not null
       and p.mes between 1 and 12 and p.anio * 100 + p.mes <= v_tope
       and en_plantel_bu(p.mid, p.anio, p.mes)
  ),
  alias as (
    select x.id, public.nombre_plano(a) a
      from (select id, nombre, nombre_iconico, nombre_jedi, nombres_anteriores from miembros
            union all select id, nombre, nombre_iconico, nombre_jedi, nombres_anteriores from tropas) x
      cross join lateral unnest(array[x.nombre, nullif(lower(coalesce(x.nombre_iconico, '')), 'no'), x.nombre_jedi]
                                || coalesce(x.nombres_anteriores, '{}')) a
     where x.id in (select mid from validos)
    union
    select era.id, era.a from era where era.id in (select mid from validos)
  ),
  tope as (           -- en cuántos informes aparece nombrada cada persona
    select al.id, count(distinct inf.ord) n
      from alias al join inf on length(al.a) >= 2 and position(al.a in inf.t) > 0
     group by al.id
  ),
  numerados as (
    select va.*, row_number() over (partition by va.mid order by va.o) k from validos va
  )
  select coalesce(jsonb_agg(jsonb_build_object('categoria', 'bu', 'anio', nu.anio, 'mes', nu.mes, 'periodo', '',
                                               'miembro_id', nu.mid, 'columna', nu.col) order by nu.o), '[]'::jsonb)
    into v_ef
    from numerados nu join tope t on t.id = nu.mid
   where nu.k <= t.n;

  perform aplicar_efectos(v_ef, 1);
  update ascensos_revisiones set efectos_bu = v_ef where id = p_revision;   -- escritura del sistema (asc_proteger la deja)

  insert into bu_pendientes (revision_id, informe, link, columna, anio, mes, linea, nombre, grado, alias, candidatos)
  select p_revision, left(coalesce(x->>'informe', ''), 200), left(coalesce(x->>'link', ''), 300), x->>'columna',
         (x->>'anio')::int, (x->>'mes')::int, left(coalesce(x->>'linea', ''), 200), left(coalesce(x->>'nombre', ''), 80),
         left(coalesce(x->>'grado', ''), 10), left(coalesce(x->>'alias', ''), 80),
         coalesce((select array_agg(c::bigint) from jsonb_array_elements_text(
                     case when jsonb_typeof(x->'candidatos') = 'array' then x->'candidatos' else '[]'::jsonb end) c
                   where c ~ '^[0-9]{1,18}$'), '{}')
    from jsonb_array_elements(coalesce(p_pendientes, '[]')) x
   where jsonb_typeof(x) = 'object' and x->>'columna' in ('misiones', 'ent_bu_part')
     and case when (x->>'anio') ~ '^[0-9]{4}$' and (x->>'mes') ~ '^[0-9]{1,2}$'
              then (x->>'mes')::int between 1 and 12 else false end;
  return jsonb_array_length(v_ef);
end $$;

-- Resolver peticiones de la BU: 'asignar' (ya es de la BU) · 'agregar' (entra a la BU) · 'crear' (tropa nueva) · 'rechazar'
create or replace function public.resolver_peticion_bu(p_ids bigint[], p_accion text, p_miembro bigint default null,
                                                       p_nombre text default null, p_grado text default null)
returns bigint language plpgsql security definer set search_path = public as $$
declare p record; v_id bigint := p_miembro; v_ef jsonb; v_nombre text := trim(regexp_replace(coalesce(p_nombre, ''), '\s+', ' ', 'g'));
begin
  if not puede_revisar() then raise exception 'Solo los Comandantes en adelante pueden resolver peticiones de la BU.'; end if;
  if public.herramienta_bloqueada('bu') then raise exception 'Esta herramienta todavía no está habilitada para su uso.'; end if;   -- MEJORA (S7)
  if coalesce(cardinality(p_ids), 0) = 0 then raise exception 'No hay nada para resolver.'; end if;
  if p_accion is null or p_accion not in ('asignar', 'agregar', 'crear', 'rechazar') then raise exception 'Acción desconocida.'; end if;
  perform 1 from bu_pendientes where id = any(p_ids) order by id for update;
  if (select count(*) from bu_pendientes where id = any(p_ids) and estado = 'pendiente') <> cardinality(p_ids) then
    raise exception 'Otra persona ya resolvió esta petición.';
  end if;

  if p_accion = 'crear' then
    if v_nombre = '' or length(v_nombre) > 60 then raise exception 'El nombre no es válido.'; end if;
    if coalesce(categoria_de_grado(p_grado) in ('soldados', 'cabos'), false) = false then
      raise exception 'Solo se crean tropas (SDO a CBOM). De Sargento en adelante se carga en Miembros de la legión.';
    end if;
    insert into tropas (nombre, grado, categoria, activo) values (v_nombre, p_grado, categoria_de_grado(p_grado), true) returning id into v_id;
  elsif p_accion in ('asignar', 'agregar') then
    if v_id is null or not (exists (select 1 from miembros where id = v_id) or exists (select 1 from tropas where id = v_id)) then
      raise exception 'No existe esa persona.';
    end if;
  end if;

  if p_accion <> 'rechazar' then
    for p in select distinct anio, mes from bu_pendientes where id = any(p_ids) order by anio, mes loop
      perform bu_agregar_plantel(v_id, p.anio, p.mes);
    end loop;
    if p_accion in ('agregar', 'crear') then   -- también en los meses siguientes que ya tienen su propia lista
      for p in select distinct r.anio, r.mes from registros r
                where r.categoria = 'bu' and r.columna = '_plantel' and r.valor is not null
                  and r.anio * 100 + r.mes > (select min(anio * 100 + mes) from bu_pendientes where id = any(p_ids))
                order by r.anio, r.mes loop
        perform bu_agregar_plantel(v_id, p.anio, p.mes);
      end loop;
    end if;
    for p in select * from bu_pendientes where id = any(p_ids) order by id loop
      v_ef := jsonb_build_array(jsonb_build_object('categoria', 'bu', 'anio', p.anio, 'mes', p.mes, 'periodo', '',
                                                   'miembro_id', v_id, 'columna', p.columna));
      perform aplicar_efectos(v_ef, 1);
      update ascensos_revisiones set efectos_bu = coalesce(efectos_bu, '[]') || v_ef where id = p.revision_id;   -- sistema
    end loop;
  end if;

  update bu_pendientes set estado = case when p_accion = 'rechazar' then 'descartado' else 'asignado' end,
         miembro_id = case when p_accion = 'rechazar' then null else v_id end, resuelto_por = auth.uid(), resuelto_en = now()
   where id = any(p_ids);
  return v_id;
end $$;

-- ---------------------------------------------------------------- actividades
create or replace function public.registrar_actividad(p_tipo text, p_fecha date, p_hora text, p_link text, p_notas text,
  p_acompanantes bigint[], p_especializacion text default null, p_ayudantes bigint[] default '{}', p_resultados jsonb default null)
returns public.actividades language plpgsql security definer set search_path = public as $$
declare v_autor bigint; v_yo miembros; v_part bigint[]; v_ayud bigint[]; v_efectos jsonb; v_fila actividades; v_max int;
  v_malos text; v_esp text; v_res jsonb; v_anio int; v_mes int; v_con text;
begin
  select miembro_id into v_autor from perfiles where id = auth.uid() and estado = 'aprobada';
  if v_autor is null then raise exception 'Tu cuenta no está vinculada a un miembro de la legión. Pedile a un administrador que la vincule.'; end if;
  if public.herramienta_bloqueada('actividad') then raise exception 'Esta herramienta todavía no está habilitada para su uso.'; end if;   -- MEJORA (S7)
  select * into v_yo from miembros where id = v_autor;
  if not exists (select 1 from tipos_actividad where id = p_tipo and activo) then raise exception 'Tipo de actividad inválido.'; end if;
  if not public.puede_tipo_actividad(p_tipo, p_fecha) then
    raise exception 'Tu rango no puede registrar este tipo de actividad.';
  end if;
  -- MEJORA (B5): "hoy" de España, igual que el control de mes de abajo
  if p_fecha is null or p_fecha > public.hoy_es() + 1 then raise exception 'La fecha no puede ser futura.'; end if;
  if p_fecha < date_trunc('month', now() at time zone 'Europe/Madrid')::date then
    raise exception 'Solo se pueden cargar actividades del mes actual.';
  end if;
  v_anio := extract(year from p_fecha)::int; v_mes := extract(month from p_fecha)::int;
  if coalesce(p_link, '') !~* '^https://([a-z]+\.)?(discord\.com|discordapp\.com)/' then
    raise exception 'El link tiene que ser un enlace de Discord (https://discord.com/...).';
  end if;

  if p_tipo in ('try_21', 'try_esp') and cardinality(coalesce(p_acompanantes, '{}')) > 0 then
    raise exception 'En una try no se puede marcar a nadie más.';
  end if;

  if p_tipo = 'try_esp' then
    v_esp := upper(trim(coalesce(p_especializacion, '')));
    if v_esp not in ('ASE', 'APE', 'RNE') then raise exception 'Elegí de qué especialización fue la try (asalto, apoyo o reconocimiento).'; end if;
    if v_yo.categoria <> 'comandantes' and coalesce(v_yo.elite, '') <> ''
       and v_esp <> (case when v_yo.elite = 'ARC' then 'RNE' else v_yo.elite end) then
      raise exception 'Solo podés registrar trys de tu especialización.';
    end if;
  elsif p_tipo = 'ent_esp' then
    -- MEJORA (C 10.1.3): la rama de una Capacitación élite se guarda si viene y es válida (ARC = reconocimiento);
    -- si no viene o no es válida queda null, sin error.
    v_esp := upper(trim(coalesce(p_especializacion, '')));
    v_esp := case when v_esp = 'ARC' then 'RNE' when v_esp in ('ASE', 'APE', 'RNE') then v_esp end;
  end if;

  -- Datos del informe
  if p_tipo in ('try_21', 'try_bu', 'try_esp') then v_res := limpiar_resultados_try(p_resultados, p_tipo);
  else v_res := limpiar_datos_actividad(p_resultados, p_tipo); end if;

  -- Acompañantes: activos y (de Sargento en adelante o élites)
  select string_agg(coalesce(m.grado || ' ' || m.nombre, '#' || a.id::text), ', ') into v_malos
    from unnest(coalesce(p_acompanantes, '{}')) a(id) left join miembros m on m.id = a.id
   where m.id is null or not m.activo
      or not (m.categoria in ('comandantes', 'oficiales', 'suboficiales') or coalesce(m.elite, '') <> '');
  if v_malos is not null then raise exception 'No se puede marcar a: %. Solo miembros activos de Sargento en adelante o élites.', v_malos; end if;

  select array_agg(id order by id) into v_part from (
    select v_autor as id union select unnest(coalesce(p_acompanantes, '{}'))
  ) t;

  v_max := case when p_tipo = 'ent_esp' then 3 else 2 end;
  if array_length(v_part, 1) > v_max then
    raise exception 'Esta actividad admite como máximo % participantes (contándote a vos).', v_max;
  end if;

  if p_tipo = 'ent_esp' then
    select string_agg(m.grado || ' ' || m.nombre, ', ') into v_malos
      from miembros m where m.id = any(v_part) and coalesce(m.elite, '') = '' and m.categoria <> 'comandantes';
    if v_malos is not null then raise exception 'En una Capacitación élite todos tienen que ser élites (o comandantes). No lo son: %.', v_malos; end if;
  end if;

  -- Ayudantes (solo en Try BU): Sargento en adelante, activos, que no sean ya organizadores
  select coalesce(array_agg(distinct a.id order by a.id), '{}') into v_ayud
    from unnest(coalesce(p_ayudantes, '{}')) a(id) where not (a.id = any(v_part));
  if cardinality(v_ayud) > 0 then
    if p_tipo <> 'try_bu' then raise exception 'Solo en una Try BU se marcan ayudantes.'; end if;
    if cardinality(v_ayud) > 15 then raise exception 'Demasiados ayudantes (máximo 15).'; end if;
    select string_agg(coalesce(m.grado || ' ' || m.nombre, '#' || a.id::text), ', ') into v_malos
      from unnest(v_ayud) a(id) left join miembros m on m.id = a.id
     where m.id is null or not m.activo or m.categoria not in ('comandantes', 'oficiales', 'suboficiales');
    if v_malos is not null then raise exception 'Como ayudantes solo se marca a oficiales y suboficiales activos. No se puede: %.', v_malos; end if;
  end if;

  -- Efectos: en qué planilla suma cada uno (oficiales/suboficiales según la categoría que tenía en esa fecha)
  select coalesce(jsonb_agg(jsonb_build_object(
      'categoria', e.registro, 'anio', v_anio, 'mes', v_mes, 'periodo', '', 'miembro_id', m.id, 'columna', e.columna)
      order by m.id, e.registro, e.columna), '[]')
    into v_efectos
    from miembros m join tipos_actividad_efectos e on e.tipo = p_tipo
   where ((m.id = any(v_part)
           and (e.rol = 'todos' or (e.rol = 'autor' and m.id = v_autor) or (e.rol = 'acompanante' and m.id <> v_autor)))
       or (m.id = any(v_ayud) and e.rol = 'ayudante'))
     and case e.registro
           when 'oficiales'    then categoria_en(m.id, p_fecha) in ('comandantes', 'oficiales')
           when 'suboficiales' then categoria_en(m.id, p_fecha) = 'suboficiales'
           when 'elites'       then coalesce(m.elite, '') <> ''
           when 'bu'           then en_plantel_bu(m.id, v_anio, v_mes)
           else false end;
  perform aplicar_efectos(v_efectos, 1);
  if p_tipo = 'try_bu' then v_res := try_bu_aplicar(v_res, v_anio, v_mes); end if;
  insert into actividades (tipo, fecha, hora, link, notas, autor_perfil, autor_miembro, participantes, ayudantes, efectos, especializacion, resultados)
  values (p_tipo, p_fecha, left(coalesce(p_hora, ''), 20), trim(p_link), coalesce(p_notas, ''), auth.uid(), v_autor, v_part, v_ayud, v_efectos, v_esp, v_res)
  returning * into v_fila;
  return v_fila;
exception
  when unique_violation then
    -- MEJORA (B6): solo el índice del link se traduce así; cualquier otro duplicado sale con su error real
    get stacked diagnostics v_con = constraint_name;
    if v_con = 'actividades_link_unico' then raise exception 'Ese link de informe ya fue cargado en otra actividad.'; end if;
    raise;
end $$;

-- Carga varias trys individuales en un solo envío: todas o ninguna
create or replace function public.registrar_trys(p_tipo text, p_fecha date, p_hora text, p_notas text, p_especializacion text, p_items jsonb)
returns setof public.actividades language plpgsql set search_path = public as $$
declare x jsonb;
begin
  if p_tipo is null or p_tipo not in ('try_21', 'try_esp') then raise exception 'Tipo de try inválido.'; end if;
  if jsonb_typeof(p_items) is distinct from 'array' or jsonb_array_length(p_items) not between 1 and 20 then
    raise exception 'Se pueden cargar entre 1 y 20 trys por envío.';
  end if;
  for x in select * from jsonb_array_elements(p_items) loop
    return next public.registrar_actividad(p_tipo, p_fecha, p_hora, x->>'link', coalesce(x->>'notas', p_notas), '{}',
                                           p_especializacion, '{}', x->'resultados');
  end loop;
end $$;

-- Anular: quien la cargó durante 10 minutos, o Comandancia / Administrador Web
create or replace function public.anular_actividad(p_id bigint) returns public.actividades
language plpgsql security definer set search_path = public as $$
declare v_fila actividades;
begin
  -- MEJORA (S4): una cuenta no aprobada o suspendida no anula nada
  if not public.cuenta_aprobada() then raise exception 'Tu cuenta no está habilitada.'; end if;
  select * into v_fila from actividades where id = p_id for update;
  if not found then raise exception 'La actividad no existe.'; end if;
  if v_fila.anulada then raise exception 'La actividad ya estaba anulada.'; end if;
  if not (es_admin() or es_comandante()) then
    if v_fila.autor_perfil is distinct from auth.uid() then
      raise exception 'Solo quien la cargó (en los primeros 10 minutos) o un comandante puede anularla.';
    end if;
    if now() - v_fila.creado_en > interval '10 minutes' then
      raise exception 'Pasaron más de 10 minutos desde que la cargaste. Pedile a un comandante que la anule.';
    end if;
  end if;
  perform aplicar_efectos(v_fila.efectos, -1);
  if v_fila.tipo = 'try_bu' then
    perform try_bu_deshacer(v_fila.resultados, extract(year from v_fila.fecha)::int, extract(month from v_fila.fecha)::int);
  end if;
  update actividades set anulada = true, anulada_por = auth.uid(), anulada_en = now() where id = p_id returning * into v_fila;
  return v_fila;
end $$;

create or replace function public.rechazar_actividad(p_id bigint, p_motivo text) returns public.actividades
language plpgsql security definer set search_path = public as $$
declare v actividades;
begin
  if not puede_revisar() then raise exception 'Solo los Comandantes en adelante pueden rechazar actividades.'; end if;
  select * into v from actividades where id = p_id for update;
  if not found then raise exception 'La actividad no existe.'; end if;
  if v.anulada then raise exception 'La actividad ya estaba anulada o rechazada.'; end if;
  perform aplicar_efectos(v.efectos, -1);
  if v.tipo = 'try_bu' then perform try_bu_deshacer(v.resultados, extract(year from v.fecha)::int, extract(month from v.fecha)::int); end if;
  update actividades set anulada = true, anulada_por = auth.uid(), anulada_en = now(),
         rechazada = true, rechazo_motivo = nullif(trim(coalesce(p_motivo, '')), '')
   where id = p_id returning * into v;
  return v;
end $$;

create or replace function public.restaurar_actividad(p_id bigint) returns public.actividades
language plpgsql security definer set search_path = public as $$
declare v actividades;
begin
  if not puede_revisar() then raise exception 'Solo los Comandantes en adelante pueden restaurar actividades.'; end if;
  select * into v from actividades where id = p_id for update;
  if not found then raise exception 'La actividad no existe.'; end if;
  if not v.rechazada then raise exception 'Solo se pueden restaurar actividades rechazadas.'; end if;
  -- MEJORA (B2): si el link ya se volvió a usar, se avisa con el mensaje de siempre (antes: error crudo de duplicado)
  if exists (select 1 from actividades where link = v.link and not anulada and id <> v.id) then
    raise exception 'Ese link de informe ya fue cargado en otra actividad.';
  end if;
  perform aplicar_efectos(v.efectos, 1);
  if v.tipo = 'try_bu' and v.resultados is not null then
    v.resultados := try_bu_aplicar(v.resultados, extract(year from v.fecha)::int, extract(month from v.fecha)::int);
  end if;
  update actividades set anulada = false, anulada_por = null, anulada_en = null, rechazada = false, rechazo_motivo = null,
         resultados = v.resultados
   where id = p_id returning * into v;
  return v;
end $$;

create or replace function public.marcar_revisado(p_miembro bigint, p_anio int, p_mes int, p_revisado boolean) returns boolean
language plpgsql security definer set search_path = public as $$
begin
  if not puede_revisar() then raise exception 'Solo los Comandantes en adelante pueden marcar revisiones.'; end if;
  if p_revisado then
    insert into revisiones_actividad (miembro_id, anio, mes, revisado_por) values (p_miembro, p_anio, p_mes, auth.uid())
      on conflict (miembro_id, anio, mes) do update set revisado_por = excluded.revisado_por, revisado_en = now();
  else
    delete from revisiones_actividad where miembro_id = p_miembro and anio = p_anio and mes = p_mes;
  end if;
  return p_revisado;
end $$;

-- ---------------------------------------------------------------- inactividades
create or replace function public.anular_inactividad(p_id bigint) returns public.inactividades
language plpgsql security definer set search_path = public as $$
declare v inactividades;
begin
  if public.mi_rango() < 6 then raise exception 'Solo Comandancia puede anular un aviso de inactividad.'; end if;
  update inactividades set anulada = true where id = p_id and not anulada returning * into v;
  if v.id is null then raise exception 'Ese aviso no existe o ya estaba anulado.'; end if;
  return v;
end $$;

-- =====================================================================================================================
--  6. SEGURIDAD (Row Level Security)
--  Sin sesión: nada. Cuenta no aprobada o suspendida: solo su propio perfil. Las RPC SECURITY DEFINER saltean el RLS:
--  sus permisos son los que controlan adentro.
-- =====================================================================================================================
alter table public.ajustes                 enable row level security;
alter table public.miembros                enable row level security;
alter table public.tropas                  enable row level security;
alter table public.perfiles                enable row level security;
alter table public.registros               enable row level security;
alter table public.eventos                 enable row level security;
alter table public.reglamento              enable row level security;
alter table public.tipos_actividad         enable row level security;
alter table public.tipos_actividad_efectos enable row level security;
alter table public.actividades             enable row level security;
alter table public.foro_temas              enable row level security;
alter table public.foro_comentarios        enable row level security;
alter table public.inactividades           enable row level security;
alter table public.ascensos_revisiones     enable row level security;
alter table public.bu_pendientes           enable row level security;
alter table public.anuncios                enable row level security;
alter table public.revisiones_actividad    enable row level security;
alter table public.cambios_nombre          enable row level security;
alter table public.historial_rangos        enable row level security;
alter table public.logs                    enable row level security;
alter table public.herramientas_bloqueadas enable row level security;

-- Restrictiva: exige cuenta aprobada (y no suspendida) para cualquier operación
do $$
declare t text;
begin
  foreach t in array array['ajustes', 'miembros', 'tropas', 'registros', 'eventos', 'reglamento', 'actividades',
                           'tipos_actividad', 'tipos_actividad_efectos', 'inactividades', 'foro_temas', 'foro_comentarios',
                           'ascensos_revisiones', 'bu_pendientes', 'anuncios', 'revisiones_actividad', 'cambios_nombre'] loop
    execute format('drop policy if exists "solo_aprobadas" on public.%I', t);
    execute format('create policy "solo_aprobadas" on public.%I as restrictive for all to authenticated
                    using ((select public.cuenta_aprobada())) with check ((select public.cuenta_aprobada()))', t);
  end loop;
  -- Lectura para cualquier cuenta aprobada
  foreach t in array array['ajustes', 'miembros', 'tropas', 'eventos', 'reglamento', 'tipos_actividad', 'tipos_actividad_efectos',
                           'actividades', 'anuncios', 'revisiones_actividad', 'cambios_nombre'] loop
    execute format('drop policy if exists "leer" on public.%I', t);
    execute format('create policy "leer" on public.%I for select to authenticated using (true)', t);
  end loop;
end $$;

-- ---------------------------------------------------------------- perfiles
-- MEJORA (S5): la tabla completa solo la ven la propia cuenta y Mariscal/Administrador Web. El resto usa perfiles_publicos.
drop policy if exists "leer" on public.perfiles;
create policy "leer" on public.perfiles for select to authenticated
  using (id = (select auth.uid()) or (select public.puede_administrar()));
drop policy if exists "solo_aprobadas" on public.perfiles;
create policy "solo_aprobadas" on public.perfiles as restrictive for select to authenticated
  using ((select public.cuenta_aprobada()) or id = (select auth.uid()));
drop policy if exists "admin_modifica" on public.perfiles;
create policy "admin_modifica" on public.perfiles for update to authenticated
  using ((select public.puede_administrar())) with check ((select public.puede_administrar()));

-- ---------------------------------------------------------------- ajustes
drop policy if exists "admin_modifica" on public.ajustes;
create policy "admin_modifica" on public.ajustes for update to authenticated
  using ((select public.es_admin())) with check ((select public.es_admin()));

-- ---------------------------------------------------------------- miembros (Comandante en adelante; borrar: Admin Web)
drop policy if exists "insertar" on public.miembros;
create policy "insertar" on public.miembros for insert to authenticated with check ((select public.puede_editar()));
drop policy if exists "modificar" on public.miembros;
create policy "modificar" on public.miembros for update to authenticated
  using ((select public.puede_editar())) with check ((select public.puede_editar()));
drop policy if exists "borrar" on public.miembros;
create policy "borrar" on public.miembros for delete to authenticated using ((select public.es_admin()));

-- ---------------------------------------------------------------- tropas (Oficial en adelante, desde la planilla de BU)
drop policy if exists "insertar" on public.tropas;
create policy "insertar" on public.tropas for insert to authenticated
  with check ((select public.mi_rango()) >= 4 and not (select public.herramienta_bloqueada('bu')));
drop policy if exists "modificar" on public.tropas;
create policy "modificar" on public.tropas for update to authenticated
  using ((select public.mi_rango()) >= 4 and not (select public.herramienta_bloqueada('bu')))
  with check ((select public.mi_rango()) >= 4 and not (select public.herramienta_bloqueada('bu')));
drop policy if exists "borrar" on public.tropas;
create policy "borrar" on public.tropas for delete to authenticated
  using ((select public.mi_rango()) >= 4 and not (select public.herramienta_bloqueada('bu')));

-- ---------------------------------------------------------------- registros (planillas)
drop policy if exists "leer" on public.registros;
create policy "leer" on public.registros for select to authenticated using (
  (columna = '_plantel' or (select public.mi_rango()) >= 4 or miembro_id = (select public.mi_miembro_id()))
  and (categoria <> 'bu' or columna not in ('advertencias', 'expulsion') or (select public.es_admin())
       or public.bu_celda_acceso(miembro_id, columna) = 'libre'));
drop policy if exists "insertar" on public.registros;
create policy "insertar" on public.registros for insert to authenticated
  with check (public.puede_editar_registro(categoria, columna, bloqueado, miembro_id));
drop policy if exists "modificar" on public.registros;
create policy "modificar" on public.registros for update to authenticated
  using (public.puede_editar_registro(categoria, columna, bloqueado, miembro_id))
  with check (public.puede_editar_registro(categoria, columna, bloqueado, miembro_id));
drop policy if exists "borrar" on public.registros;
create policy "borrar" on public.registros for delete to authenticated using ((select public.puede_editar_registro('bu'::text)));

-- ---------------------------------------------------------------- eventos (Calendario)
drop policy if exists "insertar" on public.eventos;
create policy "insertar" on public.eventos for insert to authenticated
  with check ((select public.mi_rango()) >= 2 and public.puede_tipo_evento(tipo, fecha)
              and not (select public.herramienta_bloqueada('calendario')));
drop policy if exists "modificar" on public.eventos;
create policy "modificar" on public.eventos for update to authenticated
  using (public.puede_editar_evento(creado_por, creado_en) and not (select public.herramienta_bloqueada('calendario')))
  with check (public.puede_tipo_evento(tipo, fecha) and not (select public.herramienta_bloqueada('calendario')));
drop policy if exists "borrar" on public.eventos;
create policy "borrar" on public.eventos for delete to authenticated
  using (public.puede_editar_evento(creado_por, creado_en) and not (select public.herramienta_bloqueada('calendario')));

-- ---------------------------------------------------------------- reglamento (Comandante en adelante)
drop policy if exists "insertar" on public.reglamento;
create policy "insertar" on public.reglamento for insert to authenticated with check ((select public.puede_editar()));
drop policy if exists "modificar" on public.reglamento;
create policy "modificar" on public.reglamento for update to authenticated
  using ((select public.puede_editar())) with check ((select public.puede_editar()));
drop policy if exists "borrar" on public.reglamento;
create policy "borrar" on public.reglamento for delete to authenticated using ((select public.puede_editar()));

-- ---------------------------------------------------------------- Reporte de bugs
drop policy if exists foro_temas_ver on public.foro_temas;
create policy foro_temas_ver on public.foro_temas for select to authenticated using (true);
drop policy if exists foro_temas_crear on public.foro_temas;
create policy foro_temas_crear on public.foro_temas for insert to authenticated
  with check (autor = (select auth.uid()) and (fijado = false or (select public.es_admin())));
drop policy if exists foro_temas_editar on public.foro_temas;
create policy foro_temas_editar on public.foro_temas for update to authenticated
  using (autor = (select auth.uid()) or (select public.es_admin())) with check (autor = (select auth.uid()) or (select public.es_admin()));
drop policy if exists foro_temas_borrar on public.foro_temas;
create policy foro_temas_borrar on public.foro_temas for delete to authenticated
  using (autor = (select auth.uid()) or (select public.es_admin()));

drop policy if exists foro_com_ver on public.foro_comentarios;
create policy foro_com_ver on public.foro_comentarios for select to authenticated using (true);
drop policy if exists foro_com_crear on public.foro_comentarios;
create policy foro_com_crear on public.foro_comentarios for insert to authenticated
  with check (autor = (select auth.uid()) and (select public.es_admin()));      -- solo el Administrador Web responde
drop policy if exists foro_com_editar on public.foro_comentarios;
create policy foro_com_editar on public.foro_comentarios for update to authenticated
  using (autor = (select auth.uid())) with check (autor = (select auth.uid()));
drop policy if exists foro_com_borrar on public.foro_comentarios;
create policy foro_com_borrar on public.foro_comentarios for delete to authenticated
  using (autor = (select auth.uid()) or (select public.es_admin()));

-- ---------------------------------------------------------------- inactividades
drop policy if exists inact_ver on public.inactividades;
create policy inact_ver on public.inactividades for select to authenticated using (true);
drop policy if exists inact_crear on public.inactividades;
create policy inact_crear on public.inactividades for insert to authenticated
  with check (autor_perfil = (select auth.uid()) and miembro_id = (select public.mi_miembro_id())
              and desde >= (select public.hoy_es()) - 7 and (select public.mi_rango()) >= 2
              and not (select public.herramienta_bloqueada('inactividad')));
drop policy if exists inact_editar on public.inactividades;
create policy inact_editar on public.inactividades for update to authenticated
  using ((autor_perfil = (select auth.uid()) and not (select public.herramienta_bloqueada('inactividad')))
         or (select public.es_admin()) or (select public.es_comandante()))
  with check ((autor_perfil = (select auth.uid()) and not (select public.herramienta_bloqueada('inactividad')))
              or (select public.es_admin()) or (select public.es_comandante()));
drop policy if exists inact_borrar on public.inactividades;
create policy inact_borrar on public.inactividades for delete to authenticated using ((select public.es_admin()));

-- ---------------------------------------------------------------- revisiones de ascenso (Oficial en adelante)
drop policy if exists asc_ver on public.ascensos_revisiones;
create policy asc_ver on public.ascensos_revisiones for select to authenticated using (true);
drop policy if exists asc_crear on public.ascensos_revisiones;
create policy asc_crear on public.ascensos_revisiones for insert to authenticated
  with check (creado_por = (select auth.uid()) and estado = 'borrador' and (select public.mi_rango()) >= 4
              and not (select public.herramienta_bloqueada('ascensos')));
drop policy if exists asc_editar on public.ascensos_revisiones;
create policy asc_editar on public.ascensos_revisiones for update to authenticated
  using ((estado = 'borrador' and (select public.mi_rango()) >= 4 and not (select public.herramienta_bloqueada('ascensos')))
         or (select public.es_admin()))
  with check (true);
drop policy if exists asc_borrar on public.ascensos_revisiones;
create policy asc_borrar on public.ascensos_revisiones for delete to authenticated
  using ((estado = 'borrador' and creado_por = (select auth.uid()) and not (select public.herramienta_bloqueada('ascensos')))
         or (select public.es_admin()));

-- ---------------------------------------------------------------- peticiones de la BU (Comandancia)
drop policy if exists bu_pend_ver on public.bu_pendientes;
create policy bu_pend_ver on public.bu_pendientes for select to authenticated using ((select public.puede_revisar()));

-- ---------------------------------------------------------------- anuncios (Comandante en adelante)
drop policy if exists "escribir" on public.anuncios;
create policy "escribir" on public.anuncios for all to authenticated
  using ((select public.mi_rango()) >= 6 and not (select public.herramienta_bloqueada('anuncios_cmd')))
  with check ((select public.mi_rango()) >= 6 and not (select public.herramienta_bloqueada('anuncios_cmd')));

-- ---------------------------------------------------------------- historial de rangos y logs
drop policy if exists "leer" on public.historial_rangos;
create policy "leer" on public.historial_rangos for select to authenticated using ((select public.cuenta_aprobada()));
drop policy if exists "leer" on public.logs;
create policy "leer" on public.logs for select to authenticated
  using ((select public.es_admin()) or (select public.mi_rango()) >= 7);

-- ---------------------------------------------------------------- herramientas bloqueadas
drop policy if exists "leer" on public.herramientas_bloqueadas;
create policy "leer" on public.herramientas_bloqueadas for select to authenticated using (true);
drop policy if exists admin_bloquea on public.herramientas_bloqueadas;
create policy admin_bloquea on public.herramientas_bloqueadas for insert to authenticated
  with check ((select public.puede_administrar()));
drop policy if exists admin_desbloquea on public.herramientas_bloqueadas;
create policy admin_desbloquea on public.herramientas_bloqueadas for delete to authenticated
  using ((select public.puede_administrar()));

-- =====================================================================================================================
--  7. STORAGE: bucket público "anuncios" (3 MiB, jpeg/webp/png). Cualquiera ve las fotos; sube/cambia/borra Comandancia.
-- =====================================================================================================================
insert into storage.buckets (id, name, public, file_size_limit, allowed_mime_types)
values ('anuncios', 'anuncios', true, 3145728, array['image/jpeg', 'image/webp', 'image/png'])
on conflict (id) do update set public = true, file_size_limit = excluded.file_size_limit, allowed_mime_types = excluded.allowed_mime_types;

drop policy if exists anuncios_fotos_ver on storage.objects;
drop policy if exists anuncios_fotos_subir on storage.objects;
drop policy if exists anuncios_fotos_cambiar on storage.objects;
drop policy if exists anuncios_fotos_borrar on storage.objects;
-- MEJORA: lectura de la lista del bucket para quien puede borrar (Storage necesita ver la fila para borrarla)
create policy anuncios_fotos_ver on storage.objects for select to authenticated
  using (bucket_id = 'anuncios' and (select public.mi_rango()) >= 6);
-- MEJORA (S7): respeta el bloqueo del Creador de anuncios; nombres de archivo que siempre pasan anuncios_foto_check
create policy anuncios_fotos_subir on storage.objects for insert to authenticated
  with check (bucket_id = 'anuncios' and (select public.mi_rango()) >= 6 and not (select public.herramienta_bloqueada('anuncios_cmd'))
              and name ~ '^[A-Za-z0-9_./-]{1,200}$' and name !~ '\.\.');
create policy anuncios_fotos_cambiar on storage.objects for update to authenticated
  using (bucket_id = 'anuncios' and (select public.mi_rango()) >= 6 and not (select public.herramienta_bloqueada('anuncios_cmd')))
  with check (bucket_id = 'anuncios' and (select public.mi_rango()) >= 6 and not (select public.herramienta_bloqueada('anuncios_cmd'))
              and name ~ '^[A-Za-z0-9_./-]{1,200}$' and name !~ '\.\.');
create policy anuncios_fotos_borrar on storage.objects for delete to authenticated
  using (bucket_id = 'anuncios' and (select public.mi_rango()) >= 6 and not (select public.herramienta_bloqueada('anuncios_cmd')));

-- =====================================================================================================================
--  8. PRIVILEGIOS
-- =====================================================================================================================
grant usage on schema public to anon, authenticated, service_role;

-- Tablas: anon nada; authenticated lo justo (las reglas de arriba deciden); service_role todo.
revoke all on all tables in schema public from anon, authenticated;
grant select, update                 on public.perfiles to authenticated;
grant select                         on public.perfiles_publicos to authenticated;
grant select, update                 on public.ajustes to authenticated;
grant select, insert, update, delete on public.miembros, public.tropas, public.registros, public.eventos, public.reglamento,
                                        public.foro_temas, public.foro_comentarios, public.inactividades,
                                        public.ascensos_revisiones, public.anuncios to authenticated;
grant select                         on public.tipos_actividad, public.tipos_actividad_efectos, public.actividades,
                                        public.bu_pendientes, public.revisiones_actividad, public.cambios_nombre,
                                        public.historial_rangos, public.logs to authenticated;
grant select, insert, delete         on public.herramientas_bloqueadas to authenticated;
grant all on all tables in schema public to service_role;

revoke all on all sequences in schema public from anon;
grant usage, select on all sequences in schema public to authenticated, service_role;

-- MEJORA (S8): ninguna función para anon/PUBLIC; para authenticated solo las RPC de la app y las que usan las reglas y
-- los triggers que corren con el rol de quien llama. Las internas (aplicar_efectos, en_plantel_bu, nombre_miembro,
-- categoria_en, limpiar_*, try_bu_*, bu_agregar_plantel) y las de trigger ya no se pueden llamar por /rpc.
do $$
declare f record;
begin
  for f in select p.oid::regprocedure sig from pg_proc p
            where p.pronamespace = 'public'::regnamespace
              and not exists (select 1 from pg_depend d where d.classid = 'pg_proc'::regclass and d.objid = p.oid and d.deptype = 'e') loop
    execute format('revoke all on function %s from public, anon, authenticated', f.sig);
    execute format('grant execute on function %s to service_role', f.sig);
  end loop;
end $$;

grant execute on function
  -- utilidades puras
  public.es_sistema(), public.hoy_es(), public.categoria_de_grado(text), public.es_elite(text), public.es_de_legion(text, text),
  public.rango_web(text, text), public.nombre_plano(text), public.steam_a64(text), public.steam_desde64(text),
  public.rango_evento(date, text, text), public.primero_mes_siguiente(),
  -- predicados (los usan las reglas RLS y los triggers)
  public.cuenta_de_baja(), public.cuenta_aprobada(), public.es_admin(), public.mi_rango(), public.mi_miembro_id(),
  public.es_comandante(), public.puede_editar(), public.puede_administrar(), public.puede_revisar(),
  public.herramienta_bloqueada(text), public.soy_elite(), public.soy_bu(date), public.puede_cambiar_nombre(text),
  public.puede_editar_evento(uuid, timestamptz), public.bu_celda_acceso(bigint, text), public.puede_editar_registro(text),
  public.puede_editar_registro(text, text, boolean, bigint), public.puede_tipo_actividad(text, date), public.puede_tipo_evento(text, date),
  -- RPC de la app
  public.vincular_discord(), public.completar_datos_cuenta(text, text, text, text), public.aprobar_cuenta(uuid, bigint, text, text),
  public.borrar_cuenta(uuid), public.suspender_cuenta(uuid, boolean), public.marcar_notificaciones_vistas(),
  public.ordenar_miembros(jsonb), public.ordenar_reglamento(bigint[]), public.elegir_modelo(text), public.cambiar_grado_miembro(bigint, text),
  public.cambiar_nombre(bigint, text), public.dar_baja_miembro(bigint, boolean), public.miembros_con_cuenta(),
  public.hora_servidor(), public.ajustes_planilla(int, int), public.aplicar_bu_revision(bigint, jsonb, jsonb),
  public.resolver_peticion_bu(bigint[], text, bigint, text, text),
  public.registrar_actividad(text, date, text, text, text, bigint[], text, bigint[], jsonb),
  public.registrar_trys(text, date, text, text, text, jsonb), public.anular_actividad(bigint),
  public.rechazar_actividad(bigint, text), public.restaurar_actividad(bigint),
  public.marcar_revisado(bigint, int, int, boolean), public.anular_inactividad(bigint)
to authenticated;

alter default privileges in schema public revoke execute on functions from public, anon;
alter default privileges in schema public revoke truncate, trigger, references on tables from anon, authenticated;

-- =====================================================================================================================
--  9. TIEMPO REAL (las mismas tablas que src/sb/realtime.rs::TABLAS). Realtime respeta el RLS de cada suscriptor.
-- =====================================================================================================================
do $$
declare t text;
begin
  if not exists (select 1 from pg_publication where pubname = 'supabase_realtime') then
    create publication supabase_realtime;
  end if;
  foreach t in array array['registros', 'miembros', 'eventos', 'reglamento', 'actividades', 'foro_temas', 'foro_comentarios',
                           'inactividades', 'perfiles', 'ascensos_revisiones', 'tropas', 'bu_pendientes', 'anuncios',
                           'herramientas_bloqueadas', 'revisiones_actividad'] loop
    if not exists (select 1 from pg_publication_tables where pubname = 'supabase_realtime' and schemaname = 'public' and tablename = t) then
      begin
        execute format('alter publication supabase_realtime add table public.%I', t);
      exception when others then
        raise notice 'No se pudo agregar % a supabase_realtime: %', t, sqlerrm;
      end;
    end if;
  end loop;
end $$;

-- =====================================================================================================================
--  10. DATOS SEMILLA
-- =====================================================================================================================
insert into public.ajustes (clave, valor) values ('modo_abierto', 'true') on conflict (clave) do nothing;
insert into public.ajustes (clave, valor) values ('enlaces', '{}') on conflict (clave) do nothing;

insert into public.tipos_actividad (id, nombre, orden, activo) values
  ('ent_21',     'Entrenamiento 21st',       1,  true),
  ('ent_esp',    'Capacitación élite',       2,  true),
  ('ent_bu',     'Entrenamiento BU',         3,  true),
  ('rol_pj',     'Rol de PJ',                4,  true),
  ('minirol',    'Minirol',                  5,  true),
  ('try_bu',     'Organización Try BU',      6,  true),
  ('try_esp',    'Try de especialización',   7,  true),
  ('try_21',     'Try 21st',                 8,  true),
  ('mis_21',     'Misión 21st',              9,  false),
  ('mision',     'Misión',                   9,  false),
  ('mis_bu',     'Misión BU',                10, false),
  ('cap_sombra', 'Capacitación sombra (BU)', 11, false),
  ('mis_elite',  'Misión élite',             12, false)
on conflict (id) do update set nombre = excluded.nombre, orden = excluded.orden, activo = excluded.activo;

insert into public.tipos_actividad_efectos (tipo, registro, columna, rol) values
  ('ent_21',  'oficiales',    'ents_21',    'todos'), ('ent_21',  'suboficiales', 'ents_21',  'todos'),
  ('ent_esp', 'oficiales',    'ents_esp',   'todos'), ('ent_esp', 'suboficiales', 'ents_esp', 'todos'),
  ('ent_esp', 'elites',       'n_cap',      'todos'),
  ('ent_bu',  'oficiales',    'ents_bu',    'todos'), ('ent_bu',  'suboficiales', 'ents_bu',  'todos'),
  ('ent_bu',  'bu',           'ent_bu_ent', 'todos'),
  ('rol_pj',  'oficiales',    'roles_pj',   'todos'), ('rol_pj',  'suboficiales', 'roles_pj', 'todos'),
  ('minirol', 'oficiales',    'minirol',    'todos'), ('minirol', 'suboficiales', 'minirol',  'todos'),
  ('try_bu',  'oficiales',    'try_bu',     'todos'),
  ('try_bu',  'bu',           'try_org',    'todos'), ('try_bu',  'bu',           'try_ayuda', 'ayudante'),
  ('try_esp', 'oficiales',    'try_esp',    'todos'), ('try_esp', 'suboficiales', 'try_esp',  'todos'),
  ('try_esp', 'elites',       'n_trys',     'todos'),
  ('try_21',  'oficiales',    'try_21',     'todos'), ('try_21',  'suboficiales', 'try_21',   'todos'),
  ('cap_sombra', 'bu',        'cap_ent',    'todos'),
  ('mis_elite',  'elites',    'misiones',   'todos'),
  ('mision',     'bu',        'misiones',   'todos')
on conflict do nothing;

-- Herramientas que arrancan bloqueadas ("No usar de momento"). Solo en una base recién creada (sin cuentas), para que
-- volver a correr el script no vuelva a bloquear lo que un Mariscal ya habilitó.
insert into public.herramientas_bloqueadas (id)
select x.id from (values ('bu'), ('ascensos')) as x(id)
 where not exists (select 1 from public.perfiles)
on conflict (id) do nothing;

-- Que la API vea las tablas, vistas y funciones nuevas sin esperar
notify pgrst, 'reload schema';
