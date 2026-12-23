-- Borra DEFINITIVAMENTE las tablas del Reglamento y del Reporte de bugs, con todo lo que tengan cargado.
-- No se puede deshacer. Pegar y ejecutar una vez en Supabase → SQL Editor (si se repite, no hace nada más).
-- No toca ninguna otra tabla: lo que ya quedó anotado en los Logs se conserva.

begin;

-- Sin "cascade" a propósito: si algo más dependiera de estas tablas, falla y no borra nada.
drop table if exists public.foro_comentarios;
drop table if exists public.foro_temas;
drop table if exists public.reglamento;

drop function if exists public.foro_tema_al_crear();
drop function if exists public.foro_proteger_tema();
drop function if exists public.foro_proteger_comentario();
drop function if exists public.foro_tocar_tema();
drop function if exists public.proteger_seccion_reglamento();
drop function if exists public.ordenar_reglamento(bigint[]);

commit;
