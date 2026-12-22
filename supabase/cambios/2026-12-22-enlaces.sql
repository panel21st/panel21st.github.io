-- Enlaces de Discord editables. Pegar y ejecutar una vez en Supabase → SQL Editor (se puede repetir; no borra datos).
-- Es lo mismo que ya incluye schema.sql.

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
revoke all on function public.validar_enlaces() from public, anon, authenticated;

insert into public.ajustes (clave, valor) values ('enlaces', '{}') on conflict (clave) do nothing;
