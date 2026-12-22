-- =====================================================================================================================
--  Pruebas de schema.sql (RPC, RLS y triggers clave). Correr como superusuario en un Postgres vacío DESPUÉS de
--  stubs.sql y ../schema.sql:
--     psql -v ON_ERROR_STOP=1 -d panel21_test -f stubs.sql -f ../schema.sql -f pruebas.sql
--  Todo corre en una transacción que se deshace al final. Si algo falla corta con "PRUEBA FALLIDA: …";
--  si todo anda, termina con  NOTICE:  TODAS LAS PRUEBAS OK
--  Las cuentas se simulan como PostgREST: role authenticated + request.jwt.claims con el sub.
-- =====================================================================================================================
\set ON_ERROR_STOP on
begin;

create schema t;
grant usage on schema t to anon, authenticated;

-- Cuentas de prueba: A admin (primera), M mariscal, C comandante, O oficial (TTE), S sargento, P y Q pendientes
create function t.u(p text) returns uuid language sql immutable as $$
  select ('00000000-0000-0000-0000-0000000000' || case p when 'A' then '0a' when 'M' then '0b' when 'C' then '0c'
          when 'O' then '0d' when 'S' then '0e' when 'P' then '0f' when 'Q' then '10' else '99' end)::uuid;
$$;

-- Hacerse pasar por una cuenta (como lo hace PostgREST)
create function t.como(p text) returns void language plpgsql as $$
begin
  perform set_config('request.jwt.claims', json_build_object('sub', t.u(p), 'role', 'authenticated')::text, true);
  perform set_config('role', 'authenticated', true);
end $$;

create function t.como_anon() returns void language plpgsql as $$
begin
  perform set_config('request.jwt.claims', '{"role":"anon"}', true);
  perform set_config('role', 'anon', true);
end $$;

-- Volver a superusuario (= "sistema", como el SQL Editor)
create function t.sistema() returns void language plpgsql as $$
begin
  perform set_config('role', 'none', true);
  perform set_config('request.jwt.claims', '', true);
end $$;

create function t.ok(p_cond boolean, p_msg text) returns void language plpgsql as $$
begin
  if p_cond is distinct from true then raise exception 'PRUEBA FALLIDA: %', p_msg; end if;
end $$;

-- La sentencia TIENE que fallar con un mensaje que contenga p_contiene
create function t.falla(p_sql text, p_contiene text) returns void language plpgsql as $$
begin
  begin
    execute p_sql;
  exception when others then
    if position(p_contiene in sqlerrm) = 0 then
      raise exception 'PRUEBA FALLIDA: «%» falló con «%» y se esperaba «%»', p_sql, sqlerrm, p_contiene;
    end if;
    return;
  end;
  raise exception 'PRUEBA FALLIDA: «%» no falló (se esperaba «%»)', p_sql, p_contiene;
end $$;

create function t.mid(p_nombre text) returns bigint language sql stable security definer as $$
  select id from public.miembros where nombre = p_nombre;
$$;

grant execute on all functions in schema t to anon, authenticated;

-- =====================================================================================================================
--  1. Altas: la primera cuenta es Administrador Web; solo Discord
-- =====================================================================================================================
insert into auth.users (id, raw_app_meta_data, raw_user_meta_data)
values (t.u('A'), '{"provider":"discord"}', '{"full_name":"Admin"}');
insert into auth.users (id, raw_app_meta_data, raw_user_meta_data) values
  (t.u('M'), '{"provider":"discord"}', '{"full_name":"Mariscal"}'),
  (t.u('C'), '{"provider":"discord"}', '{"full_name":"Comandante"}'),
  (t.u('O'), '{"provider":"discord"}', '{"full_name":"Oficial"}'),
  (t.u('S'), '{"provider":"discord"}', '{"full_name":"Sargento"}'),
  (t.u('P'), '{"provider":"discord"}', '{"full_name":"Pendiente"}'),
  (t.u('Q'), '{"provider":"discord"}', '{"full_name":"Pendiente2"}');

do $$
begin
  perform t.ok((select rango = 8 and estado = 'aprobada' from perfiles where id = t.u('A')), 'la primera cuenta es Administrador Web');
  perform t.ok((select rango = 0 and estado = 'datos' from perfiles where id = t.u('M')), 'las demás arrancan en datos');
  perform t.falla(format($q$insert into auth.users (id, raw_app_meta_data) values (%L, '{"provider":"email"}')$q$, t.u('Z')),
                  'solo con Discord');
  perform t.ok((select count(*) from herramientas_bloqueadas) = 2, 'semilla: bu y ascensos arrancan bloqueadas');
end $$;

-- Miembros y vínculos (como sistema)
insert into miembros (nombre, grado, categoria) values
  ('Mariscal Uno', 'MRL', 'comandantes'), ('Comandante Dos', 'CMD', 'comandantes'), ('Teniente Tres', 'TTE', 'oficiales'),
  ('Kovacs', 'SGT', 'suboficiales'), ('Baja Cinco', 'SGT', 'suboficiales');
update miembros set activo = false where nombre = 'Baja Cinco';
update perfiles set estado = 'aprobada', miembro_id = t.mid('Mariscal Uno')   where id = t.u('M');
update perfiles set estado = 'aprobada', miembro_id = t.mid('Comandante Dos') where id = t.u('C');
update perfiles set estado = 'aprobada', miembro_id = t.mid('Teniente Tres')  where id = t.u('O');
update perfiles set estado = 'aprobada', miembro_id = t.mid('Kovacs')         where id = t.u('S');
insert into auth.identities (user_id, provider, provider_id, identity_data) values
  (t.u('P'), 'discord', '5551', '{"full_name":"pendiente","avatar_url":"https://cdn.discordapp.com/avatars/1/a.png"}'),
  (t.u('Q'), 'discord', '5552', '{"full_name":"pendiente2"}');

do $$
begin
  perform t.ok((select rango from perfiles where id = t.u('M')) = 7, 'MRL vinculado = rango 7');
  perform t.ok((select rango from perfiles where id = t.u('C')) = 6, 'CMD vinculado = rango 6');
  perform t.ok((select rango from perfiles where id = t.u('O')) = 4, 'TTE vinculado = rango 4');
  perform t.ok((select rango from perfiles where id = t.u('S')) = 3, 'SGT vinculado = rango 3');
end $$;

-- =====================================================================================================================
--  2. Flujo de cuenta: vincular Discord, completar datos, aprobar
-- =====================================================================================================================
do $$
begin
  perform t.como('P');
  perform vincular_discord();
  perform completar_datos_cuenta('SGT', 'Clon Nuevo', '', 'STEAM_0:1:4242');
  perform t.ok((select estado = 'pendiente' and discord_id = '5551' and decl_steam = 'STEAM_0:1:4242' from perfiles where id = t.u('P')),
               'P completó sus datos');
  perform t.ok((select count(*) from perfiles) = 1, 'una cuenta pendiente solo ve su propio perfil');
  perform t.ok((select count(*) from perfiles_publicos) = 0, 'una cuenta pendiente no ve perfiles_publicos');
  perform t.falla($q$select aplicar_bu_revision(1, '[]', '[]')$q$, 'No tenés permiso');

  perform t.como('Q');
  perform vincular_discord();
  perform completar_datos_cuenta('SGT', 'Clon Dos', '', '76561197960265729');

  -- Un Mariscal no crea Mariscales aprobando
  perform t.como('M');
  perform t.falla(format($q$select aprobar_cuenta(%L, null, 'MRL', '')$q$, t.u('P')), 'Solo el Administrador Web puede dar rango');
  perform aprobar_cuenta(t.u('P'), null, 'SGT', '');
  perform t.ok((select estado = 'aprobada' and rango = 3 and miembro_id = t.mid('Clon Nuevo') and aprobado_por = t.u('M')
                  from perfiles where id = t.u('P')), 'aprobar_cuenta crea el miembro y da el rango automático');
  perform t.sistema();
  perform t.ok((select steam_id64 = '76561197960274213' from miembros where nombre = 'Clon Nuevo'), 'steam_a64 al aprobar');
end $$;

-- =====================================================================================================================
--  3. perfiles: RLS mínima, columnas que no se tocan, reglas de Mariscal, último Administrador Web
-- =====================================================================================================================
do $$
begin
  perform t.como('S');
  perform t.ok((select count(*) from perfiles) = 1, 'rango 3 solo lee su propio perfil');
  perform t.ok((select count(*) from perfiles_publicos) = 7, 'rango 3 lee perfiles_publicos de todas las cuentas');
  perform t.ok((select discord_avatar from perfiles_publicos where id = t.u('P')) = 'https://cdn.discordapp.com/avatars/1/a.png',
               'perfiles_publicos trae el avatar');
  perform t.falla($q$select decl_steam from perfiles_publicos$q$, 'decl_steam');
  update perfiles set rango = 5, rango_manual = true where id = t.u('S');   -- sin permiso: no cambia nada
  perform t.ok((select rango from perfiles where id = t.u('S')) = 3, 'un rango 3 no se cambia su rango');

  perform t.como('A');
  perform t.ok((select count(*) from perfiles) = 7, 'el admin lee todas las cuentas');
  perform t.falla(format($q$update perfiles set estado = 'aprobada' where id = %L$q$, t.u('Q')), 'Las cuentas se aprueban desde Pendientes');
  update perfiles set discord_id = 'hackeado', decl_steam = 'x', suspendida_por = null, rango = 2, rango_manual = true where id = t.u('S');
  perform t.ok((select rango = 2 and discord_id is null and decl_steam is null from perfiles where id = t.u('S')),
               'por la API solo cambian rango/rango_manual/miembro_id/estado');
  update perfiles set rango_manual = false where id = t.u('S');
  perform t.ok((select rango from perfiles where id = t.u('S')) = 3, 'rango automático de vuelta');
  perform t.falla(format($q$update perfiles set rango = 7 where id = %L$q$, t.u('A')), 'Tiene que quedar al menos una cuenta con Administrador Web');
  perform t.falla(format($q$update perfiles set estado = 'rechazada' where id = %L$q$, t.u('A')), 'Tiene que quedar al menos una cuenta con Administrador Web');
  perform t.falla(format($q$select borrar_cuenta(%L)$q$, t.u('A')), 'No podés borrar tu propia cuenta');

  perform t.como('M');
  update perfiles set estado = 'rechazada' where id = t.u('Q');
  perform t.ok((select estado from perfiles where id = t.u('Q')) = 'rechazada', 'un Mariscal rechaza una pendiente');
  perform t.falla(format($q$update perfiles set estado = 'rechazada' where id = %L$q$, t.u('C')), 'Los mariscales solo pueden rechazar');
  perform t.falla(format($q$update perfiles set rango = 6, rango_manual = true where id = %L$q$, t.u('M')), 'Tu propia cuenta');
  perform t.falla(format($q$update perfiles set rango = 7, rango_manual = true where id = %L$q$, t.u('S')), 'Solo el Administrador Web puede dar rango');
  perform t.falla(format($q$update perfiles set miembro_id = %s, rango_manual = false where id = %L$q$, t.mid('Mariscal Uno'), t.u('O')),
                  'Solo el Administrador Web puede dar rango');
  perform t.falla(format($q$update perfiles set suspendida = true where id = %L$q$, t.u('S')), 'Solo el Administrador Web puede suspender');
  perform t.falla(format($q$select suspender_cuenta(%L, true)$q$, t.u('C')), 'Los mariscales solo pueden suspender');
  perform t.sistema();
end $$;

-- =====================================================================================================================
--  4. Herramientas bloqueadas en el servidor
-- =====================================================================================================================
do $$
begin
  perform t.como('O');
  perform t.falla($q$insert into ascensos_revisiones (titulo, revision) values ('x', 'soldados')$q$, 'row-level security');
  perform t.falla($q$insert into herramientas_bloqueadas (id) values ('calendario')$q$, 'row-level security');

  perform t.como('A');
  insert into herramientas_bloqueadas (id) values ('calendario'), ('nombres'), ('actividad');
  perform t.ok((select bloqueada_por = t.u('A') from herramientas_bloqueadas where id = 'calendario'), 'bloqueada_por lo pone el servidor');

  perform t.como('O');
  perform t.falla(format($q$insert into eventos (fecha, hora, titulo, tipo) values (%L, '18:00', 'x', 'Misión')$q$, hoy_es() + 5),
                  'row-level security');
  perform t.falla(format($q$select cambiar_nombre(%s, 'Otro Nombre')$q$, t.mid('Kovacs')), 'todavía no está habilitada');
  perform t.como('S');
  perform t.falla(format($q$select registrar_actividad('ent_21', %L, '', 'https://discord.com/channels/1/2/9', '', '{}')$q$, hoy_es()),
                  'todavía no está habilitada');

  perform t.como('M');   -- Mariscal: las herramientas bloqueadas sí las usa
  insert into eventos (fecha, hora, titulo, tipo) values (hoy_es() + 5, '18:00', 'Del mariscal', 'Misión');
  perform t.ok((select organizadores = array[t.mid('Mariscal Uno')] from eventos where titulo = 'Del mariscal'), 'creador en organizadores');

  perform t.como('A');
  delete from herramientas_bloqueadas where id in ('calendario', 'nombres', 'actividad', 'ascensos');
  perform t.sistema();
end $$;

-- =====================================================================================================================
--  5. Calendario: autoría del servidor, organizadores, horarios
-- =====================================================================================================================
do $$
begin
  perform t.como('S');
  insert into eventos (fecha, hora, titulo, tipo, creado_por, creado_en, organizadores)
  values (hoy_es() + 3, '20:00', 'Entreno', 'Entrenamiento 21', t.u('A'), '2000-01-01',
          array[t.mid('Teniente Tres'), t.mid('Teniente Tres')]);
  perform t.ok((select creado_por = t.u('S') and creado_en = now() from eventos where titulo = 'Entreno'),
               'creado_por/creado_en los pone el servidor al crear');
  perform t.ok((select organizadores = array[t.mid('Kovacs'), t.mid('Teniente Tres')] from eventos where titulo = 'Entreno'),
               'organizadores sin repetidos y con el creador');
  update eventos set creado_por = t.u('A'), creado_en = now() + interval '1 day' where titulo = 'Entreno';
  perform t.ok((select creado_por = t.u('S') and creado_en = now() from eventos where titulo = 'Entreno'), 'al editar no cambian');
  perform t.falla(format($q$insert into eventos (fecha, hora, titulo, tipo, organizadores) values (%L, '20:00', 'x', 'Entrenamiento 21', array[%s]::bigint[])$q$,
                         hoy_es() + 4, t.mid('Baja Cinco')), 'miembros activos');
  perform t.falla(format($q$insert into eventos (fecha, hora, titulo, tipo) values (%L, '21:00', 'x', 'Entrenamiento 21')$q$, hoy_es() + 3),
                  'ya está reclamado');
  perform t.falla(format($q$insert into eventos (fecha, hora, titulo, tipo) values (%L, '20:00', 'x', 'Entrenamiento 21')$q$, hoy_es() - 2),
                  'ya pasó');
  perform t.falla(format($q$insert into eventos (fecha, hora, titulo, tipo) values (%L, '25:00', 'x', 'Entrenamiento 21')$q$, hoy_es() + 6),
                  'La hora no es válida.');
  perform t.falla(format($q$insert into eventos (fecha, hora, titulo, tipo) values (%L, '10:00', 'x', 'Reunión')$q$, hoy_es() + 6),
                  'row-level security');
  perform t.sistema();
end $$;

-- =====================================================================================================================
--  6. Actividades: registrar, mes actual, link repetido, anular (ventana de 10 minutos), ent_esp con especialización
-- =====================================================================================================================
do $$
declare v_id bigint;
begin
  perform t.como('S');
  perform registrar_actividad('ent_21', hoy_es(), '20:00', 'https://discord.com/channels/1/2/3', '', '{}', null, '{}',
                              '{"staff":"Yo","duracion":60,"lugar":"Base","consistio":"Práctica"}');
  perform t.sistema();
  perform t.ok((select valor from registros where categoria = 'suboficiales' and columna = 'ents_21' and miembro_id = t.mid('Kovacs')) = '1',
               'registrar_actividad suma en la planilla');
  perform t.como('S');
  perform t.falla(format($q$select registrar_actividad('ent_21', %L, '', 'https://discord.com/channels/1/2/3', '', '{}', null, '{}', '{"staff":"Yo","duracion":60,"lugar":"Base","consistio":"x"}')$q$, hoy_es()),
                  'Ese link de informe ya fue cargado en otra actividad.');
  perform t.falla(format($q$select registrar_actividad('ent_21', %L, '', 'https://discord.com/channels/1/2/7', '', '{}', null, '{}', '{"staff":"Yo","duracion":60,"lugar":"Base","consistio":"x"}')$q$,
                         (date_trunc('month', hoy_es()) - interval '1 day')::date), 'Solo se pueden cargar actividades del mes actual.');
  perform t.falla(format($q$select registrar_actividad('ent_21', %L, '', 'https://evil.com/x', '', '{}', null, '{}', '{"staff":"Yo","duracion":60,"lugar":"Base","consistio":"x"}')$q$, hoy_es()),
                  'tiene que ser un enlace de Discord');
  perform t.falla(format($q$select registrar_actividad('try_bu', %L, '', 'https://discord.com/channels/1/2/8', '', '{}')$q$, hoy_es()),
                  'Tu rango no puede registrar este tipo de actividad.');
  perform t.falla($q$insert into actividades (tipo, fecha, link) values ('ent_21', now()::date, 'https://discord.com/x')$q$, 'permission denied');

  select id into v_id from actividades where link = 'https://discord.com/channels/1/2/3';
  perform anular_actividad(v_id);
  perform t.sistema();
  perform t.ok((select valor from registros where categoria = 'suboficiales' and columna = 'ents_21' and miembro_id = t.mid('Kovacs')) is null,
               'anular descuenta');

  perform t.como('S');
  perform registrar_actividad('ent_21', hoy_es(), '', 'https://discord.com/channels/1/2/4', '', '{}', null, '{}',
                              '{"staff":"Yo","duracion":60,"lugar":"Base","consistio":"Práctica"}');
  perform t.sistema();
  update actividades set creado_en = now() - interval '11 minutes' where link = 'https://discord.com/channels/1/2/4';
  select id into v_id from actividades where link = 'https://discord.com/channels/1/2/4';
  perform t.como('S');
  perform t.falla(format('select anular_actividad(%s)', v_id), 'Pasaron más de 10 minutos');
  perform t.como('C');
  perform anular_actividad(v_id);   -- Comandancia sí

  perform registrar_actividad('ent_esp', hoy_es(), '', 'https://discord.com/channels/1/2/5', '', '{}', 'ase', '{}',
                              '{"staff":"C","duracion":30,"lugar":"x","consistio":"y"}');
  perform registrar_actividad('ent_esp', hoy_es(), '', 'https://discord.com/channels/1/2/6', '', '{}', 'cualquiera', '{}',
                              '{"staff":"C","duracion":30,"lugar":"x","consistio":"y"}');
  perform t.ok((select especializacion from actividades where link = 'https://discord.com/channels/1/2/5') = 'ASE', 'ent_esp guarda la rama');
  perform t.ok((select especializacion from actividades where link = 'https://discord.com/channels/1/2/6') is null, 'rama inválida = null, sin error');
  perform t.falla(format($q$select registrar_actividad('ent_esp', %L, '', 'https://discord.com/channels/1/2/10', '', array[%s]::bigint[], null, '{}', '{"staff":"C","duracion":30,"lugar":"x","consistio":"y"}')$q$,
                         hoy_es(), t.mid('Kovacs')), 'En una Capacitación élite todos tienen que ser élites (o comandantes)');
  perform t.sistema();
end $$;

-- =====================================================================================================================
--  7. Inactividades: autor del servidor, mínimo de 1 semana solo al crear, cancelar una en curso
-- =====================================================================================================================
do $$
begin
  perform t.como('S');
  insert into inactividades (miembro_id, autor_perfil, tipo, motivo, link, desde, hasta, creado_en, anulada)
  values (t.mid('Kovacs'), t.u('A'), 'total', 'Viaje largo', 'https://discord.com/channels/1/2', hoy_es(), hoy_es() + 10, '2000-01-01', true);
  perform t.ok((select autor_perfil = t.u('S') and creado_en = now() and not anulada from inactividades where motivo = 'Viaje largo'),
               'autor, fecha y estado los pone el servidor');
  update inactividades set cancelada = true where motivo = 'Viaje largo';
  perform t.ok((select cancelada and hasta = hoy_es() and cancelada_en is not null from inactividades where motivo = 'Viaje largo'),
               'cancelar una inactividad en curso (antes lo frenaba el CHECK de 1 semana)');
  perform t.falla(format($q$insert into inactividades (miembro_id, tipo, motivo, link, desde, hasta) values (%s, 'total', 'Corto plazo', 'https://discord.com/x', %L, %L)$q$,
                         t.mid('Kovacs'), hoy_es(), hoy_es() + 3), 'El mínimo es de 1 semana.');
  perform t.falla(format($q$insert into inactividades (miembro_id, tipo, motivo, link, desde, hasta) values (%s, 'total', 'Ajena total', 'https://discord.com/x', %L, %L)$q$,
                         t.mid('Teniente Tres'), hoy_es(), hoy_es() + 10), 'row-level security');
  perform t.sistema();
end $$;

-- =====================================================================================================================
--  8. Herramienta de ascensos → BU: efectos_bu solo del servidor y aplicar_bu_revision validado
-- =====================================================================================================================
do $$
declare v_id bigint; v_y int := extract(year from hoy_es())::int; v_m int := extract(month from hoy_es())::int; v_n int; v_ef jsonb;
begin
  insert into registros (categoria, anio, mes, periodo, miembro_id, columna, valor)
  values ('bu', v_y, v_m, '', t.mid('Kovacs'), '_plantel', 'SGT/');   -- Kovacs está en la BU este mes

  perform t.como('O');
  insert into ascensos_revisiones (titulo, revision, informes, efectos_bu, creado_por)
  values ('R1', 'soldados', '[{"texto":"Misión de hoy con Kovacs y Rex"}]', '[{"a":1}]', t.u('A'))
  returning id into v_id;
  perform t.ok((select efectos_bu is null and creado_por = t.u('O') from ascensos_revisiones where id = v_id), 'al crear, efectos_bu = null');
  update ascensos_revisiones set efectos_bu = '[{"b":2}]' where id = v_id;
  perform t.ok((select efectos_bu is null from ascensos_revisiones where id = v_id), 'el cliente no escribe efectos_bu');
  update ascensos_revisiones set estado = 'verificada' where id = v_id;
  perform t.ok((select verificado_por = t.u('O') from ascensos_revisiones where id = v_id), 'verificado_por del servidor');

  v_ef := jsonb_build_array(
    jsonb_build_object('miembro_id', t.mid('Kovacs'), 'anio', v_y, 'mes', v_m, 'columna', 'misiones'),
    jsonb_build_object('miembro_id', t.mid('Kovacs'), 'anio', v_y, 'mes', v_m, 'columna', 'misiones'),       -- repetido
    jsonb_build_object('miembro_id', t.mid('Teniente Tres'), 'anio', v_y, 'mes', v_m, 'columna', 'misiones'),-- no está en la BU
    jsonb_build_object('miembro_id', t.mid('Kovacs'), 'anio', v_y + 1, 'mes', v_m, 'columna', 'misiones'),   -- mes futuro
    jsonb_build_object('miembro_id', t.mid('Kovacs'), 'anio', v_y, 'mes', v_m, 'columna', 'hack'),           -- columna inválida
    jsonb_build_object('miembro_id', 'x', 'anio', 'y', 'mes', 'z', 'columna', 'misiones'));                  -- basura
  v_n := aplicar_bu_revision(v_id, v_ef, '[{"columna":"misiones","anio":"2026","mes":"13"},{"columna":"misiones","anio":2026,"mes":5,"nombre":"Rex"}]');
  perform t.ok(v_n = 1, format('aplicar_bu_revision solo suma lo válido (sumó %s)', v_n));
  perform t.ok(aplicar_bu_revision(v_id, v_ef, '[]') = 0, 'aplicar_bu_revision suma una sola vez');
  update ascensos_revisiones set estado = 'borrador', resultado = '[]' where id = v_id;   -- RLS: una verificada no la toca
  perform t.ok((select estado = 'verificada' from ascensos_revisiones where id = v_id), 'un oficial no desverifica');
  perform t.sistema();
  perform t.ok((select valor from registros where categoria = 'bu' and columna = 'misiones' and miembro_id = t.mid('Kovacs')) = '1',
               'la BU sumó 1 misión');
  perform t.ok((select count(*) from bu_pendientes where revision_id = v_id) = 1, 'peticiones inválidas descartadas');

  perform t.como('A');
  update ascensos_revisiones set estado = 'borrador' where id = v_id;
  perform t.sistema();
  perform t.ok((select valor from registros where categoria = 'bu' and columna = 'misiones' and miembro_id = t.mid('Kovacs')) is null,
               'volver a borrador descuenta lo sumado');
  perform t.ok((select efectos_bu is null from ascensos_revisiones where id = v_id), 'y limpia efectos_bu');
  perform t.ok((select count(*) from bu_pendientes where revision_id = v_id) = 0, 'y borra sus peticiones');

  perform t.como('O');   -- BU sigue bloqueada (semilla): un oficial no escribe celdas rápidas
  perform t.falla(format($q$insert into registros (categoria, anio, mes, miembro_id, columna, valor) values ('bu', %s, %s, %s, 'act_check', 'x')$q$,
                         v_y, v_m, t.mid('Kovacs')), 'row-level security');
  perform t.sistema();
end $$;

-- =====================================================================================================================
--  9. Anuncios y Storage
-- =====================================================================================================================
do $$
begin
  perform t.como('C');
  perform t.falla($q$insert into anuncios (titulo, cuerpo, foto) values ('Hola', '<p>hola</p>', 'https://evil.example.com/a.png')$q$,
                  'anuncios_foto_check');
  perform t.falla($q$insert into anuncios (titulo, cuerpo) values ('Hola', '<p onclick="robar()">hola</p>')$q$, 'HTML no permitido');
  perform t.falla($q$insert into anuncios (titulo, cuerpo) values ('Hola', '<script>alert(1)</script>')$q$, 'HTML no permitido');
  perform t.falla($q$insert into anuncios (titulo, cuerpo) values ('Hola', '<a href="javascript:alert(1)">x</a>')$q$, 'HTML no permitido');
  insert into anuncios (titulo, cuerpo, foto, autor_perfil, creado_en)
  values ('Hola', '<p><b>Bienvenidos</b> a la <a href="https://discord.com/x">legión</a></p>',
          'https://otroproyecto.supabase.co/storage/v1/object/public/anuncios/2026/12/foto-1.webp', t.u('A'), '2000-01-01');
  perform t.ok((select autor_perfil = t.u('C') and autor_nombre = 'Comandancia 21st' and creado_en = now() from anuncios where titulo = 'Hola'),
               'autor del anuncio lo pone el servidor; foto de cualquier proyecto Supabase');
  insert into anuncios (titulo, foto) values ('Local', 'https://usuario.github.io/panel/img/anuncios/bienvenida.webp');
  insert into storage.objects (bucket_id, name) values ('anuncios', '2026/12/foto-1.webp');
  perform t.falla($q$insert into storage.objects (bucket_id, name) values ('anuncios', '../fuera.webp')$q$, 'row-level security');

  perform t.como('O');
  perform t.falla($q$insert into anuncios (titulo) values ('x')$q$, 'row-level security');
  perform t.falla($q$insert into storage.objects (bucket_id, name) values ('anuncios', 'x.webp')$q$, 'row-level security');
  perform t.sistema();
end $$;

-- =====================================================================================================================
--  10. Reglamento: secciones bloqueadas y ordenar_reglamento
-- =====================================================================================================================
do $$
declare a bigint; b bigint; c bigint;
begin
  perform t.como('C');
  insert into reglamento (orden, datos) values (1, '{"titulo":"A"}') returning id into a;
  insert into reglamento (orden, datos) values (2, '{"titulo":"B"}') returning id into b;
  insert into reglamento (orden, datos) values (3, '{"titulo":"C"}') returning id into c;
  update reglamento set bloqueado = true where id = a;
  perform t.falla(format($q$update reglamento set datos = '{"titulo":"A2"}' where id = %s$q$, a), 'está bloqueada');
  perform t.falla(format('delete from reglamento where id = %s', a), 'está bloqueada');
  perform ordenar_reglamento(array[c, a]);
  perform t.ok((select array_agg(id order by orden) from reglamento) = array[c, a, b], 'ordenar_reglamento renumera 1..n');
  perform t.ok((select array_agg(orden order by orden) from reglamento) = array[1, 2, 3], 'orden 1..n');
  perform t.falla('select ordenar_reglamento(array[1, 1]::bigint[])', 'no es válido');
  perform t.como('S');
  perform t.falla(format('select ordenar_reglamento(array[%s, %s]::bigint[])', a, b), 'No tenés permiso');
  perform t.falla($q$insert into reglamento (datos) values ('{}')$q$, 'row-level security');
  perform t.sistema();
end $$;

-- =====================================================================================================================
--  11. Reporte de bugs: autor y fechas del servidor
-- =====================================================================================================================
do $$
declare v_tema bigint;
begin
  perform t.como('S');
  insert into foro_temas (titulo, texto, autor, creado_en) values ('Bug S', 'No anda', t.u('A'), '2000-01-01') returning id into v_tema;
  perform t.ok((select autor = t.u('S') and creado_en = now() from foro_temas where id = v_tema), 'autor del tema lo pone el servidor');
  perform t.falla(format($q$insert into foro_comentarios (tema_id, texto) values (%s, 'yo también')$q$, v_tema), 'row-level security');
  perform t.falla(format($q$update foro_temas set fijado = true where id = %s$q$, v_tema), 'Solo el Administrador Web puede fijar');

  perform t.como('A');
  insert into foro_comentarios (tema_id, texto, creado_en, editado_en, firma) values (v_tema, 'Arreglado', '2000-01-01', '2000-01-01', 'admin');
  perform t.ok((select creado_en = now() and editado_en is null and autor = t.u('A') from foro_comentarios where tema_id = v_tema),
               'fechas del comentario del servidor');
  update foro_comentarios set texto = 'Arreglado (v2)', editado_en = '2000-01-01' where tema_id = v_tema;
  perform t.ok((select editado_en = now() from foro_comentarios where tema_id = v_tema), 'editado_en lo pone el servidor');
  perform t.sistema();
end $$;

-- =====================================================================================================================
--  12. Funciones internas y anon
-- =====================================================================================================================
do $$
begin
  perform t.como('S');
  perform t.falla($q$select public.aplicar_efectos('[]'::jsonb, 1)$q$, 'permission denied');
  perform t.falla($q$select public.try_bu_deshacer('{}'::jsonb, 2026, 1)$q$, 'permission denied');
  perform t.falla($q$select public.bu_agregar_plantel(1, 2026, 1)$q$, 'permission denied');
  perform t.ok(hora_servidor() is not null, 'hora_servidor disponible');

  perform t.como_anon();
  perform t.falla('select count(*) from public.miembros', 'permission denied');
  perform t.falla('select count(*) from public.perfiles_publicos', 'permission denied');
  perform t.falla('select public.cuenta_aprobada()', 'permission denied');
  perform t.sistema();
end $$;

-- =====================================================================================================================
--  13. Enlaces de Discord: solo el Administrador Web, solo canales de Discord, y queda en los logs
-- =====================================================================================================================
do $$
declare v_url text := 'https://discord.com/channels/123456789012345678/123456789012345679'; n int;
begin
  perform t.como('M');
  update ajustes set valor = jsonb_build_object('trys', v_url) where clave = 'enlaces';
  get diagnostics n = row_count;
  perform t.ok(n = 0, 'el Mariscal no cambia los enlaces');
  perform t.como('A');
  update ajustes set valor = jsonb_build_object('trys', v_url, 'emoji', '<:x:1>') where clave = 'enlaces';
  perform t.falla($q$update ajustes set valor = '{"trys":"https://malo.es/channels/123456789012345678/123456789012345679"}' where clave = 'enlaces'$q$, 'canal de Discord');
  perform t.falla($q$update ajustes set valor = '{"otro":"x"}' where clave = 'enlaces'$q$, 'Enlace desconocido');
  perform t.ok(exists (select 1 from logs where accion = 'Cambió enlaces de Discord' and detalle like '%' || v_url || '%'), 'el cambio de enlaces queda en los logs');
  perform t.como('S');
  perform t.ok((select valor->>'trys' = v_url from ajustes where clave = 'enlaces'), 'todos leen los enlaces');
  perform t.sistema();
end $$;

do $$ begin raise notice 'TODAS LAS PRUEBAS OK'; end $$;
rollback;
