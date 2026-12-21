//! Escalafón militar: la cadena de mando con una ficha por miembro, de mayor a menor rango.

use std::collections::HashSet;
use std::sync::Arc;

use leptos::prelude::*;

#[allow(unused_imports)]
use crate::estado::Ruta;
use crate::estado::app;
use crate::modelos::{comparar_rango, Miembro};
use crate::sb::realtime::suscribir_vista;
use crate::ui::retrato::retrato_de;
use crate::ui::Vacio;
use crate::util::{es_elite_sin_sgt, norm_rango};
use crate::vistas::orden;

/// Rangos del staff de Unity, de mayor a menor: (valor guardado, cómo se muestra, color del reborde).
pub const RANGOS_STAFF: [(&str, &str, &str); 9] = [
    ("Ejecutivo Unity", "Ejecutivos Unity", "#ef4444"),
    ("Director/a de Moderadores", "Director/a de Moderadores", "#16a34a"),
    ("Director/a de Event Masters", "Director/a de Event Master", "#eab308"),
    ("Senior Mod", "Senior Mod", "#4ade80"),
    ("Game Leader", "Game Leader", "#fde047"),
    ("Moderador de Élite", "Mod Élite", "#22d3ee"),
    ("Game Master", "Game Master", "#f97316"),
    ("Moderador/a", "Moderador", "#3b82f6"),
    ("Event Master", "Event Master", "#c2410c"),
];

pub fn color_staff(r: &str) -> &'static str {
    RANGOS_STAFF.iter().find(|x| x.0 == r).map(|x| x.2).unwrap_or("var(--borde-fuerte)")
}

/// Ids de la BU actual (última planilla de BU cargada), consultados de nuevo y actualizando el caché global.
/// Mejora: el original los cacheaba toda la sesión y no se veían los cambios de plantel hasta recargar la página.
pub async fn ids_bu_fresco() -> Arc<HashSet<i64>> {
    match crate::api::ids_bu_actual().await {
        Ok(v) => {
            let nuevo: HashSet<i64> = v.into_iter().collect();
            let a = app();
            let igual = a.ids_bu.with_untracked(|c| c.as_ref().map(|c| **c == nuevo).unwrap_or(false));
            if igual {
                a.ids_bu.get_untracked().unwrap_or_default()
            } else {
                let arc = Arc::new(nuevo);
                a.ids_bu.try_set(Some(arc.clone()));
                arc
            }
        }
        Err(_) => crate::estado::ids_bu().await,
    }
}

struct Nivel {
    titulo: &'static str,
    /// Rangos del nivel; vacío = élites que no llegan a Sargento.
    rangos: &'static [&'static str],
    /// La élite se muestra como "Todas".
    todas: bool,
    color: &'static str,
}

const NIVELES: [Nivel; 6] = [
    Nivel { titulo: "Mariscales", rangos: &["MRL"], todas: true, color: "#f5b942" },
    Nivel { titulo: "Comandantes", rangos: &["CMD B", "CMDM", "CMD1", "CMD"], todas: true, color: "#e5484d" },
    Nivel { titulo: "Capitanes", rangos: &["CPTM", "CPT1", "CPT"], todas: false, color: "#5b9cf5" },
    Nivel { titulo: "Tenientes", rangos: &["TTE1", "TTE2", "TTE", "STTE"], todas: false, color: "#3cc9a0" },
    Nivel { titulo: "Sargentos", rangos: &["SGTM", "SGT1", "SGT2", "SGT"], todas: false, color: "#a3a8c8" },
    // Élites que no llegan a Sargento (los de Sargento en adelante ya están en su nivel), como en Miembros de la legión.
    Nivel { titulo: "Élites", rangos: &[], todas: false, color: "#b98af7" },
];

fn entra(n: &Nivel, m: &Miembro) -> bool {
    if n.rangos.is_empty() {
        es_elite_sin_sgt(m.grado(), m.elite())
    } else {
        let g = norm_rango(m.grado());
        n.rangos.iter().any(|r| norm_rango(r) == g)
    }
}

/// Élite: solo si lo es, con su especialidad. De Comandante en adelante: "Todas" (+ ARC si lo es).
fn elite_esc(m: &Miembro, todas: bool) -> String {
    if todas {
        return format!("Todas{}", if m.elite() == "ARC" { " + ARC" } else { "" });
    }
    crate::config::nombre_elite(m.elite()).map(|n| n.trim_end_matches(" Élite").to_string()).unwrap_or_default()
}

#[component]
pub fn Escalafon() -> impl IntoView {
    orden::usar_orden();
    let datos: RwSignal<Option<Result<(Vec<Miembro>, Arc<HashSet<i64>>), String>>> = RwSignal::new(None);
    let cargar = move || {
        leptos::task::spawn_local(async move {
            let (m, ids) = futures::join!(crate::api::listar_miembros(), ids_bu_fresco());
            datos.try_set(Some(m.map(|m| (m, ids)).map_err(|e| e.mensaje)));
        });
    };
    cargar();
    // Mejora: el original no se actualizaba solo.
    suscribir_vista(&["miembros"], move || {
        if !orden::guardando() && !crate::ui::hay_modal() {
            cargar();
        }
    });

    move || match datos.get() {
        None => view! { <Vacio texto="Cargando…"/> }.into_any(),
        Some(Err(e)) => view! { <Vacio texto=e/> }.into_any(),
        Some(Ok((miembros, ids))) => vista(miembros, ids).into_any(),
    }
}

fn dato(etiqueta: &'static str, valor: String) -> Option<impl IntoView> {
    (!valor.is_empty()).then(|| {
        let t = valor.clone();
        view! { <div><dt>{etiqueta}</dt><dd title=t>{valor}</dd></div> }
    })
}

fn tarjeta(m: Miembro, nivel: &Nivel, ids: &Arc<HashSet<i64>>) -> impl IntoView {
    let r = retrato_de(&m, ids);
    let en_bu = ids.contains(&m.id);
    let iconico = if m.tiene_iconico() { m.nombre_iconico.clone().unwrap_or_default() } else { String::new() };
    let jedi = m.nombre_jedi.clone().unwrap_or_default().trim().to_string();
    let elite = elite_esc(&m, nivel.todas);
    let staff = m.rango_staff.clone().filter(|s| !s.is_empty());
    let nombre = m.nombre.clone();
    view! {
        <article class="esc-card" data-mid=m.id data-rango=orden::rango_attr(m.grado()) draggable=orden::draggable()>
            <div class=format!("esc-retrato {}", r.clave)>
                <img src=r.src alt="" loading="lazy" decoding="async" width="256" height="256"/>
            </div>
            <div class="esc-info">
                <div class="esc-titulo">
                    <span class="esc-grado">{m.grado().to_string()}</span>
                    <a class="esc-nombre" href=format!("#/perfil?id={}", m.id) title=nombre.clone()>{nombre.clone()}</a>
                    {en_bu.then(|| view! { <span class="etiqueta bu esc-bu" title="Miembro de la Blackout Unit">"BU"</span> })}
                </div>
                <dl class="esc-datos">
                    {dato("Nombre icónico", iconico)}
                    {dato("Nombre Jedi", jedi)}
                    {dato("Élite", elite)}
                    {staff.map(|s| {
                        let estilo = format!("--c:{}", color_staff(&s));
                        view! { <div><dt>"Rango Staff"</dt><dd><span class="staff-tag" style=estilo>{s}</span></dd></div> }
                    })}
                </dl>
            </div>
        </article>
    }
}

fn vista(miembros: Vec<Miembro>, ids: Arc<HashSet<i64>>) -> impl IntoView {
    let activos: Vec<Miembro> = miembros.into_iter().filter(|m| m.activo).collect();
    let niveles: Vec<(usize, &'static Nivel, Vec<Miembro>)> = NIVELES
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let mut l: Vec<Miembro> = activos.iter().filter(|m| entra(n, m)).cloned().collect();
            l.sort_by(comparar_rango);
            (i, n, l)
        })
        .filter(|(_, _, l)| !l.is_empty())
        .collect();
    let secciones = niveles
        .into_iter()
        .map(|(i, n, lista)| {
            let cant = format!("{} {}", lista.len(), if lista.len() == 1 { "miembro" } else { "miembros" });
            let tarjetas = lista.into_iter().map(|m| tarjeta(m, n, &ids)).collect_view();
            view! {
                <section class="esc-nivel" id=format!("esc-nivel-{i}") style=format!("--nv:{}", n.color)>
                    <header class="esc-cab"><span class="esc-cab-marca"></span><h2>{n.titulo}</h2>
                        <span class="esc-cab-n">{cant}</span></header>
                    <div class="esc-grilla">{tarjetas}</div>
                </section>
            }
        })
        .collect_view();
    let staff = RANGOS_STAFF
        .iter()
        .enumerate()
        .map(|(n, r)| {
            view! { <li style=format!("--c:{}", r.2)><span class="staff-n">{n + 1}</span><span class="staff-nombre">{r.1}</span></li> }
        })
        .collect_view();
    view! {
        <div class="esc-layout">
            <div class="esc-principal">
                <div class="esc-niveles">{secciones}</div>
            </div>
            <aside class="esc-lateral tarjeta esc-panel">
                <header class="esc-info-cab">
                    <span class="esc-info-ico"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M12 11v5"/><path d="M12 7.5h.01"/></svg></span>
                    <div><h3>"Información"</h3><small>"21st · Legión y staff"</small></div>
                </header>
                <div class="esc-info-bloque">
                    <div class="esc-info-tit"><span class="esc-info-mini"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M7 4h10v6l-5 3-5-3z"/><path d="M12 13v3"/><circle cx="12" cy="18.5" r="2.5"/></svg></span>"Escalafón militar"</div>
                    <p>"En el escalafón militar encontrarás la estructura jerárquica de la 21st y sus miembros, ordenados de mayor a menor rango. También estará información importante de cada miembro, como el nombre de su Jedi, su rango en el staff, el icónico y si es Élite o no."</p>
                </div>
                <div class="esc-info-bloque">
                    <div class="esc-info-tit"><span class="esc-info-mini"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="9" cy="8" r="3"/><path d="M3.5 19a5.5 5.5 0 0 1 11 0"/><circle cx="17" cy="9" r="2.3"/><path d="M15.5 14.2A4.5 4.5 0 0 1 21 18.5"/></svg></span>"Staff y legión"</div>
                    <p>"Para mayor coordinación y entendimiento de cuál es la relación del staff y la legión, se deja a disposición el orden de los rangos del staff. Ante cualquier consulta relacionada con lo mismo, se podrá contactar a las personas que pertenecen a él."</p>
                </div>
                <h4 class="esc-sub">"Orden de rangos del staff"</h4>
                <div class="staff-escala"><ol>{staff}</ol></div>
            </aside>
        </div>
    }
}
