-- Datos de ejemplo para probar el panel en local (dev/iniciar.cmd). NO usar en producción.
do $$ begin
  if not exists (select 1 from pg_roles where rolname = 'authenticator') then
    create role authenticator login password 'local' noinherit;
  end if;
end $$;
grant anon, authenticated, service_role to authenticator;

-- Miembros de la legión
insert into miembros (nombre, categoria, grado, numero_clon, nombre_jedi, nombre_iconico, steam_id, discord_id, elite, fecha_ingreso, fecha_rango)
select * from (values
  ('Bacara',  'comandantes', 'MRL',  '1138', '',            'Bacara', 'STEAM_0:1:1000001', '100000000000000001', '',    date '2024-01-10', date '2025-06-01'),
  ('Rex',     'comandantes', 'CMD1', '7567', '',            'No',     'STEAM_0:0:1000002', '100000000000000002', '',    date '2024-02-11', date '2025-08-01'),
  ('Kix',     'oficiales',   'CPT',  '6116', 'Ahsoka',      'No',     'STEAM_0:1:1000003', '100000000000000003', 'ARC', date '2024-03-05', date '2026-01-01'),
  ('Hardcase','oficiales',   'TTE',  '4572', '',            'No',     'STEAM_0:0:1000004', '',                   '',    date '2024-05-20', date '2026-03-01'),
  ('Jesse',   'suboficiales','SGT1', '5597', '',            'No',     'STEAM_0:1:1000005', '',                   'RNE', date '2025-01-15', date '2026-06-01'),
  ('Fives',   'suboficiales','SGT',  '5555', '',            'No',     'STEAM_0:0:1000006', '',                   '',    date '2025-04-02', date '2026-09-01'),
  ('Echo',    'suboficiales','SGTM', '1409', '',            'No',     'STEAM_0:1:1000007', '',                   'ASE', date '2025-02-09', date '2026-05-01')
) v(a,b,c,d,e,f,g,h,i,j,k)
where not exists (select 1 from miembros);

-- Cuentas (el trigger crea el perfil; la primera queda como Administrador Web)
insert into auth.users (id, email, raw_app_meta_data, raw_user_meta_data) values
  ('11111111-1111-1111-1111-111111111111', 'admin@demo.local',    '{"provider":"discord"}', '{"full_name":"Bacara"}'),
  ('22222222-2222-2222-2222-222222222222', 'oficial@demo.local',  '{"provider":"discord"}', '{"full_name":"Kix"}'),
  ('33333333-3333-3333-3333-333333333333', 'pendiente@demo.local','{"provider":"discord"}', '{"full_name":"Fives"}'),
  ('44444444-4444-4444-4444-444444444444', 'nuevo@demo.local',    '{"provider":"discord"}', '{"full_name":"Novato"}')
on conflict do nothing;

update perfiles p set
  discord_id = d.did, discord_usuario = d.usr, discord_nombre = d.nom, discord_vinculado_en = now(),
  miembro_id = (select id from miembros where nombre = d.miembro),
  estado = d.est, rango = d.rango, rango_manual = d.manual,
  decl_grado = d.grado, decl_clon = d.miembro, decl_steam = d.steam
from (values
  ('11111111-1111-1111-1111-111111111111'::uuid, '100000000000000001', 'bacara',  'Bacara', 'Bacara', 'aprobada',  8, true,  'MRL', 'STEAM_0:1:1000001'),
  ('22222222-2222-2222-2222-222222222222'::uuid, '100000000000000003', 'kix',     'Kix',    'Kix',    'aprobada',  5, false, 'CPT', 'STEAM_0:1:1000003'),
  ('33333333-3333-3333-3333-333333333333'::uuid, '100000000000000006', 'fives',   'Fives',  null,     'pendiente', 0, false, 'SGT', 'STEAM_0:0:1000006'),
  ('44444444-4444-4444-4444-444444444444'::uuid, null,                 null,      null,     null,     'datos',     0, false, null,  null)
) d(id, did, usr, nom, miembro, est, rango, manual, grado, steam)
where p.id = d.id;
update perfiles set nombre = 'Fives' where id = '33333333-3333-3333-3333-333333333333';

-- Calendario y anuncios
insert into eventos (titulo, tipo, fecha, hora, descripcion, creado_por)
select t, tp, (now() at time zone 'Europe/Madrid')::date + dd, h, ds, '11111111-1111-1111-1111-111111111111'
from (values ('Entrenamiento 21', 'Entrenamiento 21', 1, '21:00', 'Formación general'),
             ('Mini rol nocturno', 'Mini rol', 3, '22:30', ''),
             ('Try Blackout Unit', 'Try Blackout Unit', 5, '20:00', 'Pruebas de ingreso')) v(t, tp, dd, h, ds)
where not exists (select 1 from eventos);

insert into anuncios (titulo, etiqueta, bajada, cuerpo, fondo, autor_perfil, autor_nombre)
select 'Bienvenidos al nuevo panel', 'Comunicado', 'Ahora todo en Rust', '<p>El panel se <b>reescribió</b> desde cero.</p><ul><li>Más rápido</li><li>Más seguro</li></ul>', 'azul',
       '11111111-1111-1111-1111-111111111111', 'Comandancia'
where not exists (select 1 from anuncios);
