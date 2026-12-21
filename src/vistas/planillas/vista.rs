//! Modo Vista: tabla de lectura con búsqueda, orden por encabezado y la carga rápida de la BU.

use std::cmp::Ordering;
use std::collections::HashMap;

use leptos::prelude::*;
use leptos::task::spawn_local;

use super::hoja::arrastrable;
use super::insignia::insignia;
use super::{calcular_fila, grupo_rango_bu, guardar_valor, texto_calc, titulo_grupo_bu, valor_fijo, CalcFila, Clave, Ctx, CELDAS_RAPIDAS_BU};
use crate::config::{TipoCol, ValorCalc};
use crate::estado::app;
use crate::modelos::{Miembro, Registro};
use crate::ui::{aviso, aviso_error, valor};
use crate::util::{self, formato_num, numero};

#[derive(Clone, Copy, PartialEq)]
enum TipoV {
    Nombre,
    Grado,
    Fija,
    Conf(usize),
}

#[derive(Clone)]
struct ColV {
    id: String,
    titulo: String,
    tipo: TipoV,
    num: bool,
}

#[derive(Clone, PartialEq, PartialOrd)]
enum ClaveOrden {
    N(f64),
    S(String),
}

fn cmp_clave(a: &ClaveOrden, b: &ClaveOrden) -> Ordering {
    match (a, b) {
        (ClaveOrden::N(x), ClaveOrden::N(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (ClaveOrden::S(x), ClaveOrden::S(y)) => x.cmp(y),
        (ClaveOrden::N(_), ClaveOrden::S(_)) => Ordering::Less,
        (ClaveOrden::S(_), ClaveOrden::N(_)) => Ordering::Greater,
    }
}

fn columnas(ctx: Ctx) -> Vec<ColV> {
    let p = ctx.p;
    let mut v = vec![ColV { id: "nombre".into(), titulo: "Miembro".into(), tipo: TipoV::Nombre, num: false }];
    if !ctx.es_bu() {
        let t = if p.secciones.is_empty() { "Rango" } else { "Especialización" };
        v.push(ColV { id: "grado".into(), titulo: t.into(), tipo: TipoV::Grado, num: false });
    }
    if p.fija_fecha_ingreso {
        v.push(ColV { id: "fija-fecha_ingreso".into(), titulo: "Fecha ingreso".into(), tipo: TipoV::Fija, num: false });
    }
    for (i, c) in p.columnas.iter().enumerate() {
        v.push(ColV { id: c.clave.into(), titulo: c.nombre.into(), tipo: TipoV::Conf(i), num: super::es_num(c) });
    }
    v
}

/// Datos de una fila para pintar la Vista (con sus calculadas).
struct FilaV<'a> {
    m: &'a Miembro,
    calc: CalcFila,
}

impl FilaV<'_> {
    fn texto(&self, ctx: Ctx, c: usize, cs: &HashMap<Clave, Registro>) -> String {
        if ctx.p.columnas[c].tipo == TipoCol::Calculada {
            texto_calc(&self.calc[c])
        } else {
            cs.get(&(self.m.id, c)).and_then(|r| r.valor.clone()).unwrap_or_default()
        }
    }
    fn valor(&self, ctx: Ctx, col: &ColV, cs: &HashMap<Clave, Registro>) -> String {
        match col.tipo {
            TipoV::Nombre => self.m.nombre.clone(),
            TipoV::Grado => {
                if ctx.p.secciones.is_empty() {
                    self.m.grado().to_string()
                } else {
                    self.m.elite().to_string()
                }
            }
            TipoV::Fija => valor_fijo(self.m),
            TipoV::Conf(c) => self.texto(ctx, c, cs),
        }
    }
}

/// BU: Comandancia no lleva Act. check, Inactividad, Advertencias ni Expulsión; las Advertencias y la Expulsión
/// de Subteniente para arriba solo las ven y las cargan los Comandantes.
pub(crate) fn acceso_bu(ctx: Ctx, m: &Miembro, clave: &str) -> &'static str {
    let rapido = if ctx.edita_rapido() { "editar" } else { "ver" };
    if !CELDAS_RAPIDAS_BU.contains(&clave) && clave != "advertencias" {
        return rapido;
    }
    let g = grupo_rango_bu(m.grado());
    if g == "cmd" {
        return "oculto";
    }
    let a = app();
    if (clave == "advertencias" || clave == "expulsion") && g == "ofi" && !(a.mi_rango() >= 6 || a.es_admin()) {
        return "oculto";
    }
    rapido
}

fn clase_estado(v: &str) -> &'static str {
    if v.starts_with('✅') {
        "ok"
    } else if v.starts_with('🟨') {
        "medio"
    } else if v.starts_with('❌') {
        "mal"
    } else {
        "neutro"
    }
}

/// Texto sin el emoji inicial (`✅ Cumple` → `Cumple`).
fn texto_estado(v: &str) -> String {
    v.trim_start_matches(|c: char| !c.is_alphanumeric()).to_string()
}

pub(crate) fn vista(ctx: Ctx) -> AnyView {
    let filtros = (!ctx.es_bu()).then(|| {
        view! {
            <div class="herramientas vista-filtros">
                <input class="entrada" id="vista-buscar" placeholder="Buscar miembro o rango…" style="max-width:280px"
                    prop:value=move || ctx.busqueda.get_untracked() on:input=move |e| ctx.busqueda.set(valor(&e))/>
                <span class="tenue" style="font-size:12.5px">"Clic en un encabezado para ordenar"</span>
            </div>
        }
    });
    view! {
        {filtros}
        <div id="vista-tabla">{move || tabla(ctx)}</div>
    }
    .into_any()
}

fn tabla(ctx: Ctx) -> AnyView {
    let p = ctx.p;
    let es_bu = ctx.es_bu();
    let cols = columnas(ctx);
    let ncols = cols.len();
    let q = util::para_buscar(ctx.busqueda.get().trim());
    let o = if app().ordenando.get() { None } else { ctx.orden.get() };
    let Some(filas_m) = ctx.datos.with(|d| d.as_ref().map(|d| d.filas.clone())) else { return ().into_any() };
    let col_inact = ctx.col_inact();
    ctx.celdas.with(|cs| {
        let filas: Vec<FilaV> = filas_m.iter().map(|m| FilaV { m, calc: calcular_fila(p, m, cs) }).collect();
        let visible = |f: usize| {
            let m = filas[f].m;
            q.is_empty()
                || util::para_buscar(&if es_bu { m.nombre.clone() } else { format!("{} {} {}", m.nombre, m.grado(), m.elite()) }).contains(&q)
        };
        let col_total = p.columnas.iter().position(|c| c.tipo == TipoCol::Calculada && c.numerica && c.clave.contains("total") && !c.clave.contains("lid"));
        let total_de = |f: usize| -> f64 {
            match col_total {
                Some(ct) => match &filas[f].calc[ct] {
                    Some(ValorCalc::Numero(n)) => *n,
                    _ => 0.0,
                },
                None => p.columnas.iter().enumerate().filter(|(_, c)| c.tipo == TipoCol::Numero).map(|(i, _)| numero(&filas[f].texto(ctx, i, cs))).sum(),
            }
        };
        let max_total = (0..filas.len()).map(total_de).fold(1.0_f64, f64::max);

        // Grupos: Élites → uno por sección; el resto, uno solo.
        let mut grupos: Vec<(String, Vec<usize>)> = if p.secciones.is_empty() {
            vec![(String::new(), (0..filas.len()).collect())]
        } else {
            p.secciones
                .iter()
                .map(|s| (s.titulo.to_string(), (0..filas.len()).filter(|&f| s.valores.contains(&filas[f].m.elite())).collect()))
                .collect()
        };
        if let Some((id, dir)) = &o {
            if let Some(col) = cols.iter().find(|c| c.id == *id) {
                let clave = |f: usize| -> ClaveOrden {
                    let fila = &filas[f];
                    if col.tipo == TipoV::Grado {
                        if p.secciones.is_empty() {
                            ClaveOrden::N(util::indice_rango(fila.m.grado()).map(|i| i as f64).unwrap_or(-1.0))
                        } else {
                            ClaveOrden::S(fila.m.elite().to_string())
                        }
                    } else if col.num {
                        ClaveOrden::N(numero(&fila.valor(ctx, col, cs)))
                    } else {
                        ClaveOrden::S(fila.valor(ctx, col, cs).to_lowercase())
                    }
                };
                for (_, g) in grupos.iter_mut() {
                    g.sort_by(|a, b| {
                        let r = cmp_clave(&clave(*a), &clave(*b));
                        if *dir > 0 {
                            r
                        } else {
                            r.reverse()
                        }
                    });
                }
            }
        }

        let celda = |col: &ColV, f: usize| -> AnyView {
            let fila = &filas[f];
            let m = fila.m;
            match col.tipo {
                TipoV::Nombre => {
                    let ins = col_inact.is_none().then(|| insignia(ctx, ctx.inact_de(m.id), m.nombre.clone()));
                    return view! { <td class="v-nombre"><a class="link-perfil" href=format!("#/perfil?id={}", m.id)>{m.nombre.clone()}</a>{ins}</td> }.into_any();
                }
                TipoV::Grado | TipoV::Fija => {
                    let v = fila.valor(ctx, col, cs);
                    return view! { <td class="tenue">{if v.is_empty() { "—".to_string() } else { v }}</td> }.into_any();
                }
                TipoV::Conf(_) => {}
            }
            let TipoV::Conf(ci) = col.tipo else { unreachable!() };
            let c = &p.columnas[ci];
            let v = fila.texto(ctx, ci, cs);
            if Some(ci) == col_total {
                let n = numero(&v);
                let ancho = (n / max_total * 100.0).round();
                return view! {
                    <td class="num v-total"><span class="barra-total"><span style=format!("width:{ancho}%")></span></span><b>{formato_num(n)}</b></td>
                }
                .into_any();
            }
            if es_bu && acceso_bu(ctx, m, c.clave) == "oculto" {
                return view! { <td class="bu-na" title="No corresponde"></td> }.into_any();
            }
            let reg = cs.get(&(m.id, ci));
            let bloq = reg.map(|r| r.bloqueado).unwrap_or(false);
            if es_bu && c.clave == "advertencias" {
                return celda_advertencias(ctx, f, ci, m, &v, bloq);
            }
            if col.num {
                let n = numero(&v);
                return view! { <td class={if n != 0.0 { "num " } else { "num cero" }}>{if n != 0.0 { formato_num(n) } else { "–".into() }}</td> }.into_any();
            }
            if c.tipo == TipoCol::Calculada {
                let pastilla = (!v.is_empty()).then(|| view! { <span class=format!("pastilla {}", clase_estado(&v))>{texto_estado(&v)}</span> });
                return view! { <td>{pastilla}</td> }.into_any();
            }
            let ins = if Some(ci) == col_inact { Some(ctx.inact_de(m.id)).filter(|x| !x.is_empty()) } else { None };
            let ins_v = ins.clone().map(|a| insignia(ctx, a, m.nombre.clone()));
            if es_bu && CELDAS_RAPIDAS_BU.contains(&c.clave) {
                return celda_rapida(ctx, f, ci, m, &v, bloq, ins_v);
            }
            let hay_ins = ins.is_some();
            view! {
                <td class="v-texto">
                    {ins_v}
                    {if !v.is_empty() {
                        Some(view! { <span>{v.clone()}</span> }.into_any())
                    } else if !hay_ins {
                        Some(view! { <span class="tenue">"—"</span> }.into_any())
                    } else {
                        None
                    }}
                </td>
            }
            .into_any()
        };

        let mut previo: Option<&'static str> = None;
        let mut cuerpo: Vec<AnyView> = vec![];
        for (titulo, g) in &grupos {
            let fs: Vec<usize> = g.iter().copied().filter(|&f| visible(f)).collect();
            if !titulo.is_empty() {
                cuerpo.push(view! { <tr class="fila-grupo"><td colspan=ncols>{titulo.clone()}" "<span>{fs.len()}</span></td></tr> }.into_any());
            }
            if fs.is_empty() {
                let t = if q.is_empty() { "Sin miembros" } else { "Nadie coincide con la búsqueda." };
                cuerpo.push(view! { <tr><td colspan=ncols class="vacio-chico">{t}</td></tr> }.into_any());
                continue;
            }
            for &f in &fs {
                let m = filas[f].m;
                let gr = grupo_rango_bu(m.grado());
                // BU: cada grupo de rango (Comandancia, Oficiales, Suboficiales, Tropa) con su separador.
                if es_bu && o.is_none() && previo != Some(gr) {
                    previo = Some(gr);
                    let n = (0..filas.len()).filter(|&i| visible(i) && grupo_rango_bu(filas[i].m.grado()) == gr).count();
                    cuerpo.push(
                        view! { <tr class=format!("bu-sep bu-g-{gr}")><td colspan=ncols>{titulo_grupo_bu(gr)}" "<span>{n}</span></td></tr> }.into_any(),
                    );
                }
                let expulsar = es_bu && acceso_bu(ctx, m, "expulsion") != "oculto" && {
                    p.columnas.iter().position(|c| c.clave == "expulsion").map(|i| filas[f].texto(ctx, i, cs).to_uppercase() == "SI").unwrap_or(false)
                };
                let clase = [
                    if m.activo { "" } else { "inactivo" }.to_string(),
                    if es_bu { format!("bu-g-{gr}") } else { String::new() },
                    if expulsar { "bu-expulsar".into() } else { String::new() },
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
                let celdas = cols.iter().map(|c| celda(c, f)).collect_view();
                cuerpo.push(
                    view! {
                        <tr class=clase data-mid=m.id data-rango=util::norm_rango(m.grado()) title={if es_bu { m.grado().to_string() } else { String::new() }}
                            draggable=arrastrable>
                            {celdas}
                        </tr>
                    }
                    .into_any(),
                );
            }
        }

        let cabecera = cols
            .iter()
            .map(|c| {
                let ordenada = o.as_ref().map(|(id, _)| *id == c.id).unwrap_or(false);
                let flecha = o.as_ref().filter(|_| ordenada).map(|(_, d)| if *d > 0 { " ▲" } else { " ▼" }).unwrap_or("");
                let clase = format!("{} {}", if c.num { "num" } else { "" }, if ordenada { "ordenada" } else { "" });
                let (ancho_min, sin_cortar) = match c.tipo {
                    TipoV::Nombre => (Some("140"), Some("")),
                    TipoV::Conf(i) if p.columnas[i].tipo == TipoCol::Calculada && !c.num => (None, Some("")),
                    TipoV::Conf(i) if p.columnas[i].tipo == TipoCol::Texto => (Some("160"), None),
                    _ => (None, None),
                };
                let id = c.id.clone();
                let num = c.num;
                view! {
                    <th class=clase data-orden=c.id.clone() title=format!("Ordenar por {}", c.titulo) data-ancho-min=ancho_min data-sin-cortar=sin_cortar
                        on:click=move |_| {
                            // Números: primero de mayor a menor; textos: A→Z. El tercer clic vuelve al orden original.
                            let inicial = if num { -1 } else { 1 };
                            ctx.orden.update(|o| {
                                *o = match o.take() {
                                    Some((x, d)) if x == id => if d == inicial { Some((x, -inicial)) } else { None },
                                    _ => Some((id.clone(), inicial)),
                                };
                            });
                        }>
                        {format!("{}{flecha}", c.titulo)}
                    </th>
                }
            })
            .collect_view();
        let pie = cols
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if i == 0 {
                    return view! { <td><b>"Total"</b></td> }.into_any();
                }
                if !c.num {
                    return view! { <td></td> }.into_any();
                }
                let n: f64 = filas.iter().map(|fila| numero(&fila.valor(ctx, c, cs))).sum();
                view! { <td class="num"><b>{formato_num(n)}</b></td> }.into_any()
            })
            .collect_view();

        view! {
            <div class="envoltorio-tabla">
                <table class="datos tabla-vista">
                    <thead><tr>{cabecera}</tr></thead>
                    <tbody>{cuerpo}</tbody>
                    <tfoot><tr>{pie}</tr></tfoot>
                </table>
            </div>
        }
        .into_any()
    })
}

/// Carga rápida de la BU: se muestra al instante y se guarda; si falla, vuelve atrás.
fn guardar_rapido(ctx: Ctx, f: usize, ci: usize, v: String) {
    let Some(m) = ctx.fila(f) else { return };
    let col = &ctx.p.columnas[ci];
    if ctx.reg_untracked(m.id, ci).map(|r| r.bloqueado).unwrap_or(false) {
        aviso_error("Esta celda está bloqueada.");
        return;
    }
    if acceso_bu(ctx, &m, col.clave) != "editar" {
        aviso_error("No podés cargar esta celda.");
        return;
    }
    // Solo valores válidos (la base acepta cualquier texto: se valida acá).
    let valido = if col.clave == "advertencias" {
        v.is_empty() || v.parse::<u32>().is_ok()
    } else {
        v.is_empty() || col.opciones.contains(&v.as_str()) || ctx.reg_untracked(m.id, ci).and_then(|r| r.valor).as_deref() == Some(v.as_str())
    };
    if !valido {
        aviso_error("No podés cargar esta celda.");
        return;
    }
    let nombre = m.nombre.clone();
    let titulo = col.nombre;
    spawn_local(async move {
        let texto = if v.is_empty() { "vacío".to_string() } else { v.clone() };
        if guardar_valor(ctx, f, ci, (!v.is_empty()).then_some(v)).await {
            aviso(format!("{nombre}: {titulo} {texto}."));
        }
    });
}

fn celda_rapida(ctx: Ctx, f: usize, ci: usize, m: &Miembro, v: &str, bloq: bool, ins: Option<AnyView>) -> AnyView {
    let col = &ctx.p.columnas[ci];
    let val = v.to_uppercase();
    let es_act = col.clave == "act_check";
    let clase = match val.as_str() {
        "SI" => {
            if es_act {
                "si"
            } else {
                "alerta"
            }
        }
        "NO" => {
            if es_act {
                "no"
            } else {
                "neutro"
            }
        }
        _ => "",
    };
    let etiqueta = |x: &str| -> String {
        match x.to_uppercase().as_str() {
            "" => "—".into(),
            "SI" => "Sí".into(),
            "NO" => "No".into(),
            _ => x.to_string(),
        }
    };
    if acceso_bu(ctx, m, col.clave) != "editar" || bloq {
        let hay_ins = ins.is_some();
        let pill = if !val.is_empty() {
            Some(view! { <span class=format!("bu-pill {clase}")>{etiqueta(v)}</span> }.into_any())
        } else if !hay_ins {
            Some(view! { <span class="tenue">"—"</span> }.into_any())
        } else {
            None
        };
        let candado = (bloq && ctx.edita_rapido()).then(|| view! { " "<span title="Celda bloqueada">"🔒"</span> });
        return view! { <td class="v-texto bu-celda">{ins}{pill}{candado}</td> }.into_any();
    }
    let mut ops: Vec<String> = vec!["".into(), "SI".into(), "NO".into()];
    if !val.is_empty() && val != "SI" && val != "NO" {
        ops.push(v.to_string());
    }
    let aria = format!("{} de {}", col.nombre, m.nombre);
    view! {
        <td class="v-texto bu-celda">
            {ins}
            <select class=format!("bu-sel {clase}") data-qf=f data-qc=ci aria-label=aria
                on:change=move |e| guardar_rapido(ctx, f, ci, valor(&e))>
                {ops.into_iter().map(|o| {
                    let sel = o.to_uppercase() == val;
                    let t = etiqueta(&o);
                    view! { <option value=o selected=sel>{t}</option> }
                }).collect_view()}
            </select>
        </td>
    }
    .into_any()
}

fn celda_advertencias(ctx: Ctx, f: usize, ci: usize, m: &Miembro, v: &str, bloq: bool) -> AnyView {
    let n = numero(v);
    let num = move || {
        view! { <b class={if n != 0.0 { "bu-adv-n con" } else { "bu-adv-n " }}>{if n != 0.0 { format!("⚠ {}", formato_num(n)) } else { "0".into() }}</b> }
    };
    if acceso_bu(ctx, m, "advertencias") != "editar" || bloq {
        return view! {
            <td class="num">{if n != 0.0 { num().into_any() } else { view! { <span class="tenue">"–"</span> }.into_any() }}</td>
        }
        .into_any();
    }
    let paso = move |d: f64| {
        let x = (n + d).max(0.0);
        guardar_rapido(ctx, f, ci, if x != 0.0 { formato_num(x) } else { String::new() });
    };
    view! {
        <td class="num">
            <span class="bu-stepper">
                <button type="button" data-adv="-1" data-qf=f data-qc=ci disabled={n == 0.0} title="Quitar una advertencia" on:click=move |_| paso(-1.0)>"−"</button>
                {num()}
                <button type="button" data-adv="1" data-qf=f data-qc=ci title="Sumar una advertencia" on:click=move |_| paso(1.0)>"+"</button>
            </span>
        </td>
    }
    .into_any()
}
