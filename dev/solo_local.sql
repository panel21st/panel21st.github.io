-- SOLO entorno local: avisa cada cambio de las tablas publicadas con pg_notify('panel_cambios'),
-- para que dev/gateway.py lo reenvíe por WebSocket como Supabase Realtime. No aplicar en Supabase.
create or replace function public.dev_notificar() returns trigger
language plpgsql as $$
declare
  nuevo jsonb := case when tg_op = 'DELETE' then null else to_jsonb(new) end;
  viejo jsonb := case when tg_op = 'INSERT' then null else to_jsonb(old) end;
  msg text;
begin
  msg := jsonb_build_object('table', tg_table_name, 'type', tg_op, 'record', nuevo, 'old_record', viejo)::text;
  if octet_length(msg) > 7900 then  -- límite de pg_notify: se manda solo la clave
    msg := jsonb_build_object('table', tg_table_name, 'type', tg_op,
             'record', case when nuevo is null then null else jsonb_build_object('id', nuevo->'id') end,
             'old_record', case when viejo is null then null else jsonb_build_object('id', viejo->'id') end)::text;
  end if;
  perform pg_notify('panel_cambios', msg);
  return null;
end $$;

do $$
declare t text;
begin
  for t in select tablename from pg_publication_tables where pubname = 'supabase_realtime' and schemaname = 'public' loop
    execute format('drop trigger if exists dev_realtime on public.%I', t);
    execute format('create trigger dev_realtime after insert or update or delete on public.%I for each row execute function public.dev_notificar()', t);
  end loop;
end $$;

-- SOLO entorno local: el Storage de dev/gateway.py sirve las fotos en http://127.0.0.1:54321/..., así que la regla de
-- la foto de anuncios también acepta esa dirección (en Supabase rige solo la de schema.sql).
alter table public.anuncios drop constraint if exists anuncios_foto_local_check;
alter table public.anuncios drop constraint if exists anuncios_foto_check;
alter table public.anuncios add constraint anuncios_foto_check check (
  foto is null
  or foto ~ '^https://[a-z0-9-]{1,63}\.supabase\.co/storage/v1/object/public/anuncios/[A-Za-z0-9_./-]{1,200}$'
  or foto ~ '^https://[A-Za-z0-9.-]{1,253}(:[0-9]{1,5})?(/[A-Za-z0-9._~-]{1,80}){0,6}/img/anuncios/[a-z0-9_-]{1,60}\.(webp|jpg|png)$'
  or foto ~ '^http://127\.0\.0\.1:54321/storage/v1/object/public/anuncios/[A-Za-z0-9_./-]{1,200}$');
