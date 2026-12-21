//! Detalle de una revisión guardada: verificarla (corregir nombres, juntar, borrar) o ver la verificada.
//!
//! Mejoras: si la revisión quedó verificada pero no sumó en Actividad BU (falló el segundo paso), se avisa en la página
//! (10.1.20); los posibles duplicados y el plan de la BU se calculan solo al repintar, no en cada tecla (10.3.4).

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use super::bu::{agrupar_peticiones, aplicar, efectos_guardados, plan_bu, plantel_bu, texto_bu, FilaPlantel, Indice, Plan};
use super::comun::{celda_informes, fecha_hora, fila_informes, ordenar_personas, resumen, siguiente_orden, tabla_ascenso, ver_informes, Datos, OrdenAsc, Revision};
use super::lector::{
    clave_nueva, clave_par, grupos_de_informe, informe_de, leer_informe, norm_nombre, persona_de, plano, posibles_duplicados, rangos_grupo, texto_grupos,
    tipo, tipos_usados, Era, InformeAsc, Leido, PersonaAsc, TIPOS,
};
use crate::estado::app;
use crate::modelos::Miembro;
use crate::sb::rest::de;
use crate::sb::Error;
use crate::ui::{aviso, aviso_error, confirmar, fallo, hay_modal, tildado, valor, Vacio};
use crate::util::{ir_a, plural};
use crate::vistas::miembros::{abrir, copiar_texto};

const ERROR_OTRO: &str = "Otra persona modificó esta revisión mientras la editabas (o ya fue verificada). Recargá la página para ver la versión actual.";

/// Guarda solo si nadie la modificó desde que se cargó (`actualizado_en` igual).
async fn guardar_revision(id: i64, cambios: &serde_json::Value, actualizado_en: &str) -> Result<Revision, Error> {
    let mut v: Vec<Revision> = de("ascensos_revisiones").eq("id", id).eq("actualizado_en", actualizado_en).update(cambios).await?;
    v.pop().ok_or_else(|| Error::nuevo(ERROR_OTRO))
}

#[component]
pub fn Detalle(id: i64, datos: Datos) -> impl IntoView {
    let carga: RwSignal<Option<Result<Option<Revision>, String>>> = RwSignal::new(None);
    let bu: RwSignal<Option<Arc<(Indice, Vec<FilaPlantel>)>>> = RwSignal::new(None);
    let personas_bu = datos.personas.clone();
    spawn_local(async move {
        let (r, p) = futures::join!(de("ascensos_revisiones").select("*").eq("id", id).uno::<Revision>(), plantel_bu());
        bu.try_set(Some(Arc::new((Indice::nuevo((*personas_bu).clone()), p.unwrap_or_default()))));
        carga.try_set(Some(r.map_err(|e| e.mensaje)));
    });
    move || match (carga.get(), bu.get()) {
        (Some(Err(e)), _) => view! { <Vacio texto=e/> }.into_any(),
        (Some(Ok(None)), _) => view! {
            <div class="vacio">"Esa revisión no existe o fue borrada. "<br/><br/><a class="btn" href="#/ascensos?ver=pendientes">"Volver"</a></div>
        }
        .into_any(),
        (Some(Ok(Some(r))), Some(b)) => view! { <Cuerpo rev=r datos=datos.clone() bu=b/> }.into_any(),
        _ => view! { <Vacio texto="Cargando…"/> }.into_any(),
    }
}

/// Estado de la página de una revisión (todo `Copy`).
#[derive(Clone, Copy)]
struct Est {
    rev: RwSignal<Revision>,
    personas: StoredValue<Vec<PersonaAsc>>,
    /// Se incrementa para repintar la tabla y lo que depende de ella.
    version: RwSignal<u32>,
    cambios: RwSignal<bool>,
    otro_guardo: RwSignal<bool>,
    orden: RwSignal<OrdenAsc>,
    seleccion: RwSignal<HashSet<String>>,
    descartados: StoredValue<HashSet<String>>,
    no_viejos: StoredValue<HashSet<String>>,
    abiertos: StoredValue<HashSet<String>>,
    ocupado: RwSignal<bool>,
}

impl Est {
    fn repintar(&self) {
        self.version.update(|v| *v += 1);
    }
    fn marcar_cambios(&self) {
        self.cambios.set(true);
    }
}

struct Fijos {
    informes: Arc<Vec<InformeAsc>>,
    leidos: Arc<Vec<Leido>>,
    bu: Arc<(Indice, Vec<FilaPlantel>)>,
    creada: chrono::NaiveDate,
}

fn tipo_inf(informes: &[InformeAsc], i: usize) -> String {
    informes.get(i).map(|x| x.tipo.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| "otro".into())
}

fn plan_actual(e: &Est, f: &Fijos) -> Plan {
    let rev = e.rev.get_untracked();
    match &rev.efectos_bu {
        Some(v) => Plan { efectos: efectos_guardados(v), pendientes: vec![], informes_bu: 1 },
        None => e.personas.with_value(|ps| plan_bu(&f.informes, &f.leidos, &f.bu.0, &f.bu.1, f.creada, ps)),
    }
}

/// Filas cuyo nombre coincide con un nombre anterior de alguien: (fila, persona, fila con el nombre actual si está).
fn nombres_viejos(e: &Est, ix: &Indice) -> Vec<(PersonaAsc, Miembro, Option<PersonaAsc>)> {
    e.personas.with_value(|ps| {
        let mut out = vec![];
        for p in ps {
            let pp = plano(&p.nombre);
            if pp.is_empty() {
                continue;
            }
            for m in ix.personas.iter().filter(|m| m.activo && plano(&m.nombre) != pp && m.nombres_anteriores.iter().any(|x| plano(x) == pp)) {
                if e.no_viejos.with_value(|s| s.contains(&format!("{},{}", p.k, m.id))) {
                    continue;
                }
                let actual = ps.iter().find(|x| x.k != p.k && plano(&x.nombre) == plano(&m.nombre)).cloned();
                out.push((p.clone(), m.clone(), actual));
            }
        }
        out
    })
}

/// Junta varias personas en una: por cada tipo se cuentan los informes sin repetir más lo agregado a mano;
/// liderazgos y subliderazgos se suman.
fn unir(e: &Est, informes: &[InformeAsc], ks: &[String], queda_k: &str) -> Option<PersonaAsc> {
    let mut res = None;
    e.personas.update_value(|ps| {
        let grupo: Vec<PersonaAsc> = ps.iter().filter(|p| ks.contains(&p.k)).cloned().collect();
        let mut infs: Vec<usize> = grupo.iter().flat_map(|p| p.informes.iter().copied()).collect::<HashSet<_>>().into_iter().collect();
        infs.sort();
        let mut por = BTreeMap::new();
        for (t, _, _) in TIPOS {
            let de_informes = infs.iter().filter(|i| tipo_inf(informes, **i) == t).count() as i64;
            let a_mano: i64 = grupo.iter().map(|p| (p.por(t) - p.informes.iter().filter(|i| tipo_inf(informes, **i) == t).count() as i64).max(0)).sum();
            if de_informes + a_mano != 0 {
                por.insert(t.to_string(), de_informes + a_mano);
            }
        }
        let era: Vec<Era> = grupo.iter().flat_map(|p| p.era.clone()).collect();
        let lider = grupo.iter().map(|p| p.lider).sum();
        let sub = grupo.iter().map(|p| p.sub).sum();
        if let Some(q) = ps.iter_mut().find(|p| p.k == queda_k) {
            q.por = por;
            q.lider = lider;
            q.sub = sub;
            q.informes = infs;
            if !era.is_empty() {
                q.era = era;
            }
            q.recalcular();
            res = Some(q.clone());
        }
        ps.retain(|p| p.k == queda_k || !ks.contains(&p.k));
    });
    e.seleccion.update(|s| ks.iter().for_each(|k| {
        s.remove(k);
    }));
    res
}

#[component]
fn Cuerpo(rev: Revision, datos: Datos, bu: Arc<(Indice, Vec<FilaPlantel>)>) -> impl IntoView {
    let a = app();
    let informes: Vec<InformeAsc> = rev.informes.iter().map(informe_de).collect();
    let leidos: Vec<Leido> = informes.iter().map(|i| leer_informe(&i.texto)).collect();
    let creada = crate::util::ts_es(&rev.creado_en).map(|d| d.date()).unwrap_or_else(crate::util::hoy);
    let f = Arc::new(Fijos { informes: Arc::new(informes), leidos: Arc::new(leidos), bu, creada });
    let borrador = rev.estado == "borrador";
    let puede_borrar = a.es_admin() || (borrador && rev.creado_por.as_deref() == Some(a.mi_perfil_id().as_str()));
    let e = Est {
        personas: StoredValue::new(rev.resultado.iter().map(persona_de).collect()),
        rev: RwSignal::new(rev),
        version: RwSignal::new(0),
        cambios: RwSignal::new(false),
        otro_guardo: RwSignal::new(false),
        orden: RwSignal::new(OrdenAsc::default()),
        seleccion: RwSignal::new(HashSet::new()),
        descartados: StoredValue::new(HashSet::new()),
        no_viejos: StoredValue::new(HashSet::new()),
        abiertos: StoredValue::new(HashSet::new()),
        ocupado: RwSignal::new(false),
    };

    // Tiempo real: si otro guardó, recarga sola (o avisa si hay cambios sin guardar).
    let sub = crate::sb::realtime::suscribir(&["ascensos_revisiones"], move |c| {
        let id = e.rev.with_untracked(|r| r.id);
        let cid = c.nuevo.get("id").and_then(|x| x.as_i64()).or_else(|| c.viejo.get("id").and_then(|x| x.as_i64()));
        if cid != Some(id) || e.ocupado.get_untracked() {
            return; // otra revisión, o un guardado propio en curso
        }
        let nuevo = c.nuevo.get("actualizado_en").and_then(|x| x.as_str()).and_then(crate::util::parse_ts);
        let mio = e.rev.with_untracked(|r| crate::util::parse_ts(&r.actualizado_en));
        if nuevo.is_some() && nuevo == mio {
            return; // fue un guardado propio
        }
        if !e.cambios.get_untracked() && !hay_modal() {
            app().recargar();
        } else {
            e.otro_guardo.try_set(true);
        }
    });
    on_cleanup(move || crate::sb::realtime::cancelar(sub));

    let fc = f.clone();
    let dc = datos.clone();
    let cabecera = move || {
        e.version.track();
        let rev = e.rev.get();
        let grupos: Vec<String> = {
            let mut g: Vec<String> = vec![];
            for x in fc.informes.iter() {
                for y in grupos_de_informe(x, &rev.revision) {
                    if !g.contains(&y) {
                        g.push(y);
                    }
                }
            }
            g
        };
        let lista = e.personas.get_value();
        let n_inf = fc.informes.len();
        view! {
            <a class="btn-link" href=format!("#/ascensos?ver={}", if borrador { "pendientes" } else { "historial" })>
                {if borrador { "← Sin verificar" } else { "← Historial de ascensos" }}</a>
            <section class=if borrador { "tarjeta asc-cabecera" } else { "tarjeta asc-cabecera captura" } id="asc-captura">
                <div class="asc-cab-titulo">
                    <div><h2>{if rev.titulo.is_empty() { format!("Revisión #{}", rev.id) } else { rev.titulo.clone() }}</h2>
                        <div class="tenue">
                            {format!("Cuenta {} · {n_inf} informes · cargada por {} el {}", texto_grupos(&grupos), dc.autor(&rev.creado_por), fecha_hora(&rev.creado_en))}
                            {(!borrador).then(|| view! {
                                <br/>"Verificada por "<strong>{dc.autor(&rev.verificado_por)}</strong>{format!(" el {}", fecha_hora(rev.verificado_en.as_deref().unwrap_or("")))}
                            })}
                        </div></div>
                    <span class=if borrador { "pastilla medio" } else { "pastilla ok" }>{if borrador { "Sin verificar" } else { "✓ Verificada" }}</span>
                </div>
                {resumen(&lista, n_inf)}
                {(!borrador).then(|| view! {
                    <div class="envoltorio-tabla">{tabla_ascenso(lista.clone(), fc.informes.clone(), e.orden, dc.clone())}</div>
                })}
            </section>
        }
    };

    let cuerpo = if borrador { verificacion(e, f.clone(), puede_borrar).into_any() } else { verificada(e, f.clone(), puede_borrar).into_any() };
    view! { {cabecera}{cuerpo} }
}

fn copiar_como_texto(e: &Est) {
    let titulo = e.rev.with_untracked(|r| r.titulo.clone());
    let mut ps = e.personas.get_value();
    ordenar_personas(&mut ps, &OrdenAsc::default());
    let mut txt = format!("{titulo} (verificada)\n");
    let lineas: Vec<String> = ps
        .iter()
        .map(|p| {
            let det: Vec<String> = TIPOS.iter().filter(|t| p.por(t.0) != 0).map(|t| format!("{} {}", p.por(t.0), t.2.to_lowercase())).collect();
            format!(
                "{} {}: {} actividad{}{}{}{}",
                p.grado,
                p.nombre,
                p.actividades,
                if p.actividades == 1 { "" } else { "es" },
                if det.is_empty() { String::new() } else { format!(" ({})", det.join(", ")) },
                if p.lider != 0 { format!(" · {} liderazgo{}", p.lider, if p.lider == 1 { "" } else { "s" }) } else { String::new() },
                if p.sub != 0 { format!(" · {} subliderazgo{}", p.sub, if p.sub == 1 { "" } else { "s" }) } else { String::new() },
            )
        })
        .collect();
    txt.push_str(&lineas.join("\n"));
    spawn_local(async move {
        if copiar_texto(&txt).await {
            aviso("Copiado.");
        } else {
            aviso_error("No se pudo copiar.");
        }
    });
}

fn borrar_revision(e: Est, borrador: bool) {
    spawn_local(async move {
        let (id, titulo) = e.rev.with_untracked(|r| (r.id, r.titulo.clone()));
        if !confirmar("Borrar revisión", &format!("¿Borrar \"{titulo}\"? No se puede deshacer."), "Borrar").await {
            return;
        }
        match de("ascensos_revisiones").eq("id", id).delete().await {
            Ok(()) => {
                aviso("Revisión borrada.");
                ir_a(&format!("#/ascensos?ver={}", if borrador { "pendientes" } else { "historial" }));
            }
            Err(err) => fallo(&err),
        }
    });
}

// ------------------------------------------------------------------ verificada (solo lectura)

fn verificada(e: Est, f: Arc<Fijos>, puede_borrar: bool) -> impl IntoView {
    let es_admin = app().es_admin();
    let sin_bu = move || e.rev.with(|r| r.efectos_bu.is_none());
    let f2 = f.clone();
    let sumar = move |_| {
        let f = f2.clone();
        e.ocupado.set(true);
        spawn_local(async move {
            let id = e.rev.with_untracked(|r| r.id);
            let ps = e.personas.get_value();
            match aplicar(id, &f.informes, f.creada, &ps).await {
                Ok(t) => {
                    aviso(if t.is_empty() { "Listo.".to_string() } else { t });
                    app().recargar();
                }
                Err(err) => {
                    fallo(&err);
                    e.ocupado.try_set(false);
                }
            }
        });
    };
    let desverificar = move |_| {
        spawn_local(async move {
            if !confirmar("Volver a sin verificar", "La revisión vuelve a \"sin verificar\" y se puede corregir de nuevo.", "Continuar").await {
                return;
            }
            let (id, act) = e.rev.with_untracked(|r| (r.id, r.actualizado_en.clone()));
            match guardar_revision(id, &json!({ "estado": "borrador" }), &act).await {
                Ok(_) => app().recargar(),
                Err(err) => fallo(&err),
            }
        });
    };
    let f3 = f.clone();
    let seccion_bu = move || {
        e.rev.track();
        let plan = plan_actual(&e, &f3);
        let pendiente_bu = e.rev.with_untracked(|r| r.efectos_bu.is_none()) && plan.informes_bu > 0;
        let texto = if plan.informes_bu > 0 { texto_bu(&plan.efectos, &plan.pendientes, &f3.bu.0, !pendiente_bu) } else { None };
        view! {
            {pendiente_bu.then(|| view! {
                <div class="aviso-cambio">"Esta revisión está verificada pero todavía no sumó sus misiones y entrenamientos en Actividad BU. Tocá "<strong>"Sumar a Actividad BU"</strong>"."</div>
            })}
            {texto}
        }
    };
    let f4 = f.clone();
    view! {
        <div class="asc-acciones">
            <button class="btn" id="asc-ver-informes" on:click=move |_| ver_informes((*f4.informes).clone())>"Ver informes originales"</button>
            " "<button class="btn" id="asc-copiar" on:click=move |_| copiar_como_texto(&e)>"Copiar como texto"</button>
            <Show when=sin_bu>
                " "<button class="btn" id="asc-sumar-bu" title="Suma las misiones y entrenamientos BU de esta revisión en Actividad BU"
                    disabled=move || e.ocupado.get() on:click=sumar.clone()>"Sumar a Actividad BU"</button>
            </Show>
            {es_admin.then(|| view! { " "<button class="btn" id="asc-desverificar" on:click=desverificar>"Volver a sin verificar"</button> })}
            {puede_borrar.then(|| view! { " "<button class="btn peligro" id="asc-borrar" on:click=move |_| borrar_revision(e, false)>"Borrar revisión"</button> })}
        </div>
        <p class="ayuda">"Lista para sacarle una captura y mandarla por Discord."</p>
        {seccion_bu}
    }
}

// ------------------------------------------------------------------ borrador (verificación)

fn tipos_visibles(e: &Est, f: &Fijos) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = e.personas.with_value(|ps| tipos_usados(ps));
    for inf in f.informes.iter() {
        if let Some(t) = tipo(&inf.tipo) {
            if !v.contains(&t.0) {
                v.push(t.0);
            }
        }
    }
    v.sort_by_key(|t| super::lector::indice_tipo(t));
    v
}

fn juntar(e: Est, f: Arc<Fijos>, ks: Vec<String>) {
    let grupo: Vec<PersonaAsc> = e.personas.with_value(|ps| ps.iter().filter(|p| ks.contains(&p.k)).cloned().collect());
    if grupo.len() < 2 {
        return;
    }
    abrir("Juntar personas", "", move |modal| {
        let queda = RwSignal::new(grupo[0].k.clone());
        let (ks, f, m2) = (ks.clone(), f.clone(), modal.clone());
        let enviar = move |ev: leptos::ev::SubmitEvent| {
            ev.prevent_default();
            if let Some(q) = unir(&e, &f.informes, &ks, &queda.get_untracked()) {
                m2.cerrar();
                e.marcar_cambios();
                e.repintar();
                aviso(format!("Juntados en {} {}: {} actividades.", q.grado, q.nombre, q.actividades));
            }
        };
        let opciones = grupo
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let k = p.k.clone();
                view! {
                    <label class="opcion-tarjeta" style="margin-bottom:6px">
                        <input type="radio" name="queda" value=k.clone() checked=i == 0 on:change=move |_| queda.set(k.clone())/>
                        <span><strong>{format!("{} {}", p.grado, p.nombre)}</strong>
                            <small>{format!("{} actividades · {} liderazgos · {} subliderazgos", p.actividades, p.lider, p.sub)}</small></span>
                    </label>
                }
            })
            .collect_view();
        let m3 = modal.clone();
        view! {
            <p style="margin:0 0 12px">{format!("Se van a juntar {} nombres en uno solo. ¿Con qué nombre y rango queda?", grupo.len())}</p>
            <form id="form-juntar" on:submit=enviar>
                {opciones}
                <div class="modal-pie"><button type="button" class="btn" on:click=move |_| m3.cerrar()>"Cancelar"</button><button class="btn primario">"Juntar"</button></div>
            </form>
        }
        .into_any()
    });
}

/// Confirmado: la fila figuraba con un nombre viejo de `mid`. Queda con el actual (y se junta si ya estaba).
fn es_nombre_viejo(e: Est, f: &Fijos, k: &str, mid: i64) {
    let Some((p, m, actual)) = nombres_viejos(&e, &f.bu.0).into_iter().find(|(p, m, _)| p.k == k && m.id == mid) else { return };
    e.personas.update_value(|ps| {
        if let Some(x) = ps.iter_mut().find(|x| x.k == p.k) {
            x.era.push(Era { n: plano(&p.nombre), id: m.id });
            if actual.is_none() {
                x.nombre = m.nombre.clone();
            }
        }
    });
    let queda = match &actual {
        Some(act) => unir(&e, &f.informes, &[act.k.clone(), p.k.clone()], &act.k),
        None => e.personas.with_value(|ps| ps.iter().find(|x| x.k == p.k).cloned()),
    };
    e.marcar_cambios();
    e.repintar();
    if let Some(q) = queda {
        aviso(format!("Queda como {} {}: {}.", q.grado, m.nombre, plural(q.actividades, "actividad", "actividades")));
    }
}

fn guardar(e: Est, f: Arc<Fijos>, verificar: bool) {
    if e.ocupado.get_untracked() {
        return;
    }
    e.personas.update_value(|ps| {
        for p in ps.iter_mut() {
            p.nombre = p.nombre.split_whitespace().collect::<Vec<_>>().join(" ");
            p.recalcular();
        }
    });
    let ps = e.personas.get_value();
    if ps.iter().any(|p| p.nombre.is_empty()) {
        e.repintar();
        return aviso_error("Hay personas sin nombre: completalas o borralas.");
    }
    let mut vistos = HashSet::new();
    let rep: Vec<String> = ps.iter().filter(|p| !vistos.insert(norm_nombre(&p.nombre))).map(|p| p.nombre.clone()).collect();
    if !rep.is_empty() {
        e.repintar();
        return aviso_error(format!("Hay nombres repetidos ({}): juntalos antes de guardar.", rep.join(", ")));
    }
    spawn_local(async move {
        if verificar {
            let dups = e.descartados.with_value(|d| posibles_duplicados(&ps, d).len());
            let plan = plan_actual(&e, &f);
            let n_pet = agrupar_peticiones(&plan.pendientes).len() as i64;
            let msg = format!(
                "Se guarda la revisión {} y queda verificada en el historial. Después ya no se puede modificar.{}{}",
                if ps.is_empty() { "sin tropas para ascender".to_string() } else { format!("con {}", plural(ps.len() as i64, "persona", "personas")) },
                if dups > 0 { format!(" Todavía hay {dups} posible{s} duplicado{s} sin revisar.", s = if dups == 1 { "" } else { "s" }) } else { String::new() },
                if !plan.efectos.is_empty() || !plan.pendientes.is_empty() {
                    format!(
                        " En Actividad BU se suman {}{}.",
                        plural(plan.efectos.len() as i64, "actividad", "actividades"),
                        if plan.pendientes.is_empty() { String::new() } else { format!(" y {} como petición", plural(n_pet, "nombre queda", "nombres quedan")) }
                    )
                } else {
                    String::new()
                }
            );
            if !confirmar("Verificar y guardar", &msg, "Verificar").await {
                return;
            }
        }
        let (id, act) = e.rev.with_untracked(|r| (r.id, r.actualizado_en.clone()));
        let mut cuerpo = json!({ "resultado": ps });
        if verificar {
            cuerpo["estado"] = json!("verificada");
        }
        e.ocupado.set(true);
        let r = guardar_revision(id, &cuerpo, &act).await;
        if r.is_err() || !verificar {
            e.ocupado.try_set(false);
        }
        match r {
            Ok(nueva) => {
                e.rev.try_set(nueva);
                e.cambios.try_set(false);
                e.otro_guardo.try_set(false);
                aviso(if verificar { "Revisión verificada. Ya está en el historial de ascensos." } else { "Cambios guardados." });
                if verificar {
                    match aplicar(id, &f.informes, f.creada, &ps).await {
                        Ok(t) if !t.is_empty() => aviso(t),
                        Ok(_) => {}
                        Err(err) => fallo(&err),
                    }
                    e.ocupado.try_set(false);
                    app().recargar();
                } else {
                    e.repintar();
                }
            }
            Err(err) => fallo(&err),
        }
    });
}

fn verificacion(e: Est, f: Arc<Fijos>, puede_borrar: bool) -> impl IntoView {
    let rangos_rev: Vec<&'static str> = {
        let mut v: Vec<&'static str> = rangos_grupo("soldados").iter().chain(rangos_grupo("cabos")).copied().collect();
        v.reverse();
        v
    };
    let n_sel = move || e.seleccion.with(|s| s.len());
    let f_ag = f.clone();
    let agregar_persona = move |_| {
        let t = tipos_visibles(&e, &f_ag).first().copied().unwrap_or("otro");
        e.personas.update_value(|ps| {
            ps.push(PersonaAsc {
                k: clave_nueva(),
                nombre: String::new(),
                grado: rangos_grupo("soldados")[0].to_string(),
                por: BTreeMap::from([(t.to_string(), 1)]),
                actividades: 1,
                ..Default::default()
            })
        });
        e.orden.set(OrdenAsc { id: "nombre".into(), dir: 1 });
        e.marcar_cambios();
        e.repintar();
        spawn_local(async {
            gloo_timers::future::TimeoutFuture::new(0).await;
            use wasm_bindgen::JsCast;
            if let Some(el) = crate::util::window()
                .document()
                .and_then(|d| d.query_selector(".asc-editable input[data-campo=nombre][value=\"\"]").ok().flatten())
                .and_then(|x| x.dyn_into::<web_sys::HtmlElement>().ok())
            {
                let _ = el.focus();
            }
        });
    };
    let f_j = f.clone();
    let juntar_sel = move |_| juntar(e, f_j.clone(), e.seleccion.get_untracked().into_iter().collect());
    let borrar_sel = move |_| {
        spawn_local(async move {
            let n = e.seleccion.with_untracked(|s| s.len());
            if !confirmar("Borrar personas", &format!("¿Sacar a {n} persona{} de esta revisión?", if n == 1 { "" } else { "s" }), "Borrar").await {
                return;
            }
            let sel = e.seleccion.get_untracked();
            e.personas.update_value(|ps| ps.retain(|p| !sel.contains(&p.k)));
            e.seleccion.set(HashSet::new());
            e.marcar_cambios();
            e.repintar();
        });
    };

    // Avisos de nombres anteriores y duplicados (se recalculan al repintar).
    let f_av = f.clone();
    let avisos = move || {
        e.version.track();
        let interrogantes = nombres_viejos(&e, &f_av.bu.0);
        let ya: HashSet<String> = interrogantes.iter().filter_map(|(p, _, a)| a.as_ref().map(|a| clave_par(&p.k, &a.k))).collect();
        let ps = e.personas.get_value();
        let desc: HashSet<String> = e.descartados.with_value(|d| d.union(&ya).cloned().collect());
        let dups = posibles_duplicados(&ps, &desc);
        let f_v = f_av.clone();
        let viejos = (!interrogantes.is_empty()).then(|| {
            let n = interrogantes.len();
            let filas = interrogantes
                .into_iter()
                .map(|(p, m, actual)| {
                    let antes = m.nombres_anteriores.iter().find(|x| plano(x) == plano(&p.nombre)).cloned().unwrap_or_default();
                    let (pk, pk2, mid) = (p.k.clone(), p.k.clone(), m.id);
                    let f_v = f_v.clone();
                    view! {
                        <div class="asc-dup">
                            <span>"¿"<b>{format!("{} {}", p.grado, p.nombre)}</b>" "<span class="tenue">{format!("({})", p.actividades)}</span>" es "
                                <b>{format!("{} {}", m.grado(), m.nombre)}</b>"? "
                                <span class="tenue">{format!("Antes se llamaba {antes}.{}", if actual.is_some() { " Se juntan sus actividades." } else { "" })}</span></span>
                            <button class="btn chico" on:click=move |_| es_nombre_viejo(e, &f_v, &pk, mid)>"Sí, es"</button>
                            <button class="btn-link" on:click=move |_| { e.no_viejos.update_value(|s| { s.insert(format!("{pk2},{mid}")); }); e.repintar(); }>"No"</button>
                        </div>
                    }
                })
                .collect_view();
            view! { <div class="asc-dups asc-viejos"><strong>{format!("❓ Pueden ser nombres anteriores ({n})")}</strong>{filas}</div> }
        });
        let f_d = f_av.clone();
        let duplicados = (!dups.is_empty()).then(|| {
            let n = dups.len();
            let filas = dups
                .into_iter()
                .take(12)
                .map(|(i, j)| {
                    let (a, b) = (ps[i].clone(), ps[j].clone());
                    let ks = vec![a.k.clone(), b.k.clone()];
                    let par = clave_par(&a.k, &b.k);
                    let f_d = f_d.clone();
                    view! {
                        <div class="asc-dup">
                            <span>"¿"<b>{format!("{} {}", a.grado, a.nombre)}</b>" "<span class="tenue">{format!("({})", a.actividades)}</span>" y "
                                <b>{format!("{} {}", b.grado, b.nombre)}</b>" "<span class="tenue">{format!("({})", b.actividades)}</span>" son la misma persona?"</span>
                            <button class="btn chico" on:click=move |_| juntar(e, f_d.clone(), ks.clone())>"Juntar"</button>
                            <button class="btn-link" on:click=move |_| { e.descartados.update_value(|d| { d.insert(par.clone()); }); e.repintar(); }>"No"</button>
                        </div>
                    }
                })
                .collect_view();
            view! { <div class="asc-dups"><strong>{format!("Posibles duplicados ({n})")}</strong>{filas}</div> }
        });
        view! { {viejos}{duplicados} }
    };

    // Tabla editable.
    let f_t = f.clone();
    let tabla = move || {
        e.version.track();
        let orden = e.orden.get();
        let tipos = tipos_visibles(&e, &f_t);
        e.personas.update_value(|ps| ordenar_personas(ps, &orden));
        let ps = e.personas.get_value();
        let mut vistos = HashSet::new();
        let repetidos: HashSet<String> = ps.iter().map(|p| norm_nombre(&p.nombre)).filter(|n| !vistos.insert(n.clone())).collect();
        let cols = 8 + tipos.len();
        let th = |id: String, t: String, clase: &'static str| {
            let (id2, id3) = (id.clone(), id.clone());
            let flecha = if orden.id == id { if orden.dir > 0 { " ▲" } else { " ▼" } } else { "" };
            view! {
                <th class=clase data-orden=id2 data-ancho-min=(id == "nombre").then_some("170")
                    on:click=move |_| e.orden.update(|o| *o = siguiente_orden(o, &id3))>{t}{flecha}</th>
            }
        };
        let filas: Vec<AnyView> = if ps.is_empty() {
            vec![view! { <tr><td colspan=cols class="vacio-chico">"No hay tropas para ascender en esta revisión. La podés verificar igual."</td></tr> }.into_any()]
        } else {
            ps.iter()
                .flat_map(|p| {
                    let k = p.k.clone();
                    let abierto = RwSignal::new(e.abiertos.with_value(|s| s.contains(&k)));
                    let k_ab = k.clone();
                    Effect::new(move |_| {
                        let v = abierto.get();
                        e.abiertos.update_value(|s| {
                            if v {
                                s.insert(k_ab.clone());
                            } else {
                                s.remove(&k_ab);
                            }
                        });
                    });
                    let total = RwSignal::new(p.actividades);
                    let rep = repetidos.contains(&norm_nombre(&p.nombre));
                    let (k1, k2, k3, k4, k5) = (k.clone(), k.clone(), k.clone(), k.clone(), k.clone());
                    let editar = move |k: String, f: Box<dyn FnOnce(&mut PersonaAsc)>| {
                        e.personas.update_value(|ps| {
                            if let Some(x) = ps.iter_mut().find(|x| x.k == k) {
                                f(x);
                            }
                        });
                        e.marcar_cambios();
                    };
                    let num = move |campo: String, v: i64, k: String| {
                        let cero = RwSignal::new(v == 0);
                        view! {
                            <td class="num"><input class="entrada mini num" class:cero=move || cero.get() type="number" min="0" data-campo=campo.clone() value=v
                                on:input=move |ev| {
                                    let n = valor(&ev).trim().parse::<f64>().map(|x| x.max(0.0) as i64).unwrap_or(0);
                                    cero.set(n == 0);
                                    let c = campo.clone();
                                    editar(k.clone(), Box::new(move |x| {
                                        if let Some(t) = c.strip_prefix("t_") { x.por.insert(t.to_string(), n); x.recalcular(); total.set(x.actividades); }
                                        else if c == "lider" { x.lider = n; } else if c == "sub" { x.sub = n; }
                                    }));
                                }/></td>
                        }
                    };
                    let grados = rangos_rev.iter().map(|g| view! { <option selected=*g == p.grado>{*g}</option> }).collect_view();
                    let nombre_borrar = format!("{} {}", p.grado, p.nombre);
                    let fila = view! {
                        <tr data-k=k.clone() class:seleccionada=move || e.seleccion.with(|s| s.contains(&k1))>
                            <td><input type="checkbox" aria-label="Seleccionar" prop:checked=move || e.seleccion.with(|s| s.contains(&k2))
                                on:change=move |ev| { let si = tildado(&ev); e.seleccion.update(|s| { if si { s.insert(k3.clone()); } else { s.remove(&k3); } }); }/></td>
                            <td><select class="entrada mini" data-campo="grado" on:change=move |ev| { let v = valor(&ev); editar(k4.clone(), Box::new(move |x| x.grado = v)); }>{grados}</select></td>
                            <td><input class="entrada mini asc-nombre" class:error=rep data-campo="nombre" value=p.nombre.clone() maxlength="60"
                                on:input=move |ev| { let v = valor(&ev); editar(k5.clone(), Box::new(move |x| x.nombre = v)); }
                                on:change=move |_| e.repintar()/></td>
                            {tipos.iter().map(|t| num(format!("t_{t}"), p.por(t), k.clone())).collect_view()}
                            <td class="num asc-total"><b data-total="">{move || total.get()}</b></td>
                            {num("lider".into(), p.lider, k.clone())}{num("sub".into(), p.sub, k.clone())}
                            <td>{celda_informes(p, abierto)}</td>
                            <td><button class="btn-link peligro" title=format!("Borrar a {}", p.nombre) on:click={
                                let k = k.clone();
                                let nb = nombre_borrar.clone();
                                move |_| {
                                    let (k, nb) = (k.clone(), nb.clone());
                                    spawn_local(async move {
                                        if !confirmar("Borrar persona", &format!("¿Sacar a {nb} de esta revisión?"), "Borrar").await { return; }
                                        e.personas.update_value(|ps| ps.retain(|x| x.k != k));
                                        e.seleccion.update(|s| { s.remove(&k); });
                                        e.marcar_cambios();
                                        e.repintar();
                                    });
                                }
                            }>"Borrar"</button></td>
                        </tr>
                    }
                    .into_any();
                    let mut v = vec![fila];
                    if let Some(x) = fila_informes(p, &f_t.informes, cols, abierto) {
                        v.push(x);
                    }
                    v
                })
                .collect()
        };
        let todos_sel = ps.iter().map(|p| p.k.clone()).collect::<Vec<_>>();
        view! {
            <div class="envoltorio-tabla asc-tabla"><table class="datos tabla-vista asc-editable"><thead><tr>
                <th style="width:34px"><input type="checkbox" id="asc-sel-todo" aria-label="Seleccionar todos"
                    on:change=move |ev| { let si = tildado(&ev); e.seleccion.update(|s| for k in &todos_sel { if si { s.insert(k.clone()); } else { s.remove(k); } }); }/></th>
                {th("grado".into(), "Rango".into(), "")}{th("nombre".into(), "Nombre".into(), "")}
                {tipos.iter().map(|t| th(format!("t_{t}"), tipo(t).map(|x| x.2).unwrap_or("").into(), "num")).collect_view()}
                {th("actividades".into(), "Total".into(), "num")}{th("lider".into(), "Liderazgos".into(), "num")}{th("sub".into(), "Subliderazgos".into(), "num")}
                <th>"En los informes"</th><th></th>
            </tr></thead><tbody>{filas}</tbody></table></div>
        }
    };

    let f_bu = f.clone();
    let seccion_bu = move || {
        e.version.track();
        let plan = plan_actual(&e, &f_bu);
        (plan.informes_bu > 0).then(|| texto_bu(&plan.efectos, &plan.pendientes, &f_bu.bu.0, false)).flatten()
    };
    let (f_g1, f_g2, f_vi) = (f.clone(), f.clone(), f.clone());
    view! {
        <Show when=move || e.otro_guardo.get()>
            <div class="aviso-cambio">"Otra persona guardó cambios en esta revisión. "<button class="btn chico" id="asc-recargar" on:click=move |_| app().recargar()>"Recargar"</button></div>
        </Show>
        <section class="tarjeta asc-verificar">
            <header class="asc-ver-cab">
                <div><h3>"Verificación"</h3>
                    <p class="tenue">"Revisá los nombres, corregí lo que haga falta y tocá "<strong>"Verificar y guardar"</strong>"."</p></div>
                <div class="asc-ver-botones"><span class="tenue" id="asc-estado-cambios">{move || if e.cambios.get() { "Cambios sin guardar" } else { "" }}</span>
                    " "<button class="btn" id="asc-guardar-cambios" disabled=move || !e.cambios.get() || e.ocupado.get() on:click=move |_| guardar(e, f_g1.clone(), false)>"Guardar cambios"</button>
                    " "<button class="btn primario" id="asc-verificar" disabled=move || e.ocupado.get() on:click=move |_| guardar(e, f_g2.clone(), true)>"✓ Verificar y guardar"</button></div>
            </header>
            {avisos}
            <div class="herramientas asc-herr">
                <button class="btn chico" id="asc-agregar-p" on:click=agregar_persona>"+ Agregar persona"</button>
                <button class="btn chico" id="asc-ver-informes" on:click=move |_| ver_informes((*f_vi.informes).clone())>"Ver informes originales"</button>
                <span class="espacio"></span>
                <button class="btn chico" id="asc-juntar-sel" disabled=move || n_sel() < 2 on:click=juntar_sel>
                    {move || format!("Juntar seleccionados{}", if n_sel() > 1 { format!(" ({})", n_sel()) } else { String::new() })}</button>
                <button class="btn chico peligro" id="asc-borrar-sel" disabled=move || n_sel() == 0 on:click=borrar_sel>
                    {move || format!("Borrar seleccionados{}", if n_sel() > 0 { format!(" ({})", n_sel()) } else { String::new() })}</button>
            </div>
            {tabla}
            <p class="ayuda">"Tocá los informes de una persona para ver en cuáles aparece. Un nombre marcado en rojo está repetido: juntalo o corregilo antes de verificar."</p>
            {seccion_bu}
        </section>
        <div class="asc-acciones">
            {puede_borrar.then(|| view! { <button class="btn peligro" id="asc-borrar" on:click=move |_| borrar_revision(e, true)>"Borrar revisión"</button> })}
        </div>
    }
}
