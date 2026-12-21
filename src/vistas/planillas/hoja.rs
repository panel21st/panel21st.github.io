//! Modo Planilla: la hoja tipo Excel (selección, teclado, edición optimista, totales).

use std::sync::Arc;

use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;

use super::insignia::insignia;
use super::{
    alternar_bloqueo, calcular_fila, enfocar_hoja, error_numero, guardar_valor, parece_numero, texto_calc, tras_dibujar, valor_fijo,
    CalcFila, Ctx, Edicion,
};
use crate::config::{nombre_elite, TipoCol, ValorCalc};
use crate::estado::app;
use crate::modelos::Miembro;
use crate::ui::{aviso, valor};
use crate::util::{self, formato_num, nombre_mes, numero};

/// `draggable="true"` en las filas mientras el modo orden está activo (Administrador Web).
pub(crate) fn arrastrable() -> Option<&'static str> {
    let a = app();
    (a.es_admin() && a.ordenando.get()).then_some("true")
}

// ------------------------------------------------------------------ barra de fórmula

pub(crate) fn barra_formula(ctx: Ctx) -> impl IntoView {
    let cols = ctx.p.columnas;
    let fila_sel = move || {
        let (f, c) = ctx.sel.get();
        ctx.datos.with(|d| d.as_ref().and_then(|d| d.filas.get(f).cloned().map(|m| (m, c, d.anio, d.mes))))
    };
    let referencia = move || match fila_sel() {
        Some((m, c, a, me)) => format!("{} {} · {} · {} {}", m.grado(), m.nombre, cols[c].nombre, nombre_mes(me), a),
        None => "—".into(),
    };
    let val = move || {
        let Some((m, c, _, _)) = fila_sel() else { return String::new() };
        ctx.celdas.with(|cs| {
            if cols[c].tipo == TipoCol::Calculada {
                format!("= {}  (calculado)", texto_calc(&calcular_fila(ctx.p, &m, cs)[c]))
            } else {
                let r = cs.get(&(m.id, c));
                format!(
                    "{}{}",
                    if r.map(|r| r.bloqueado).unwrap_or(false) { "🔒 " } else { "" },
                    r.and_then(|r| r.valor.clone()).unwrap_or_default()
                )
            }
        })
    };
    view! {
        <div class="ref" id="f-ref">{referencia}</div>
        <div class="fx">"fx"</div>
        <div class="val" id="f-val">{val}</div>
        <div class="estado-guardado" id="f-estado">{move || ctx.estado_guardado.get()}</div>
    }
}

// ------------------------------------------------------------------ hoja

pub(crate) fn hoja(ctx: Ctx) -> AnyView {
    let p = ctx.p;
    let filas = ctx.filas();
    let calcs: Arc<Vec<Memo<CalcFila>>> = Arc::new(
        filas
            .iter()
            .map(|m| {
                let m = m.clone();
                Memo::new(move |_| ctx.celdas.with(|cs| calcular_fila(p, &m, cs)))
            })
            .collect(),
    );
    // Al moverse, la celda queda a la vista (sin quedar tapada por las columnas o filas fijas).
    Effect::new(move |_| {
        let s = ctx.sel.get();
        spawn_local(async move {
            tras_dibujar().await;
            mostrar_celda(ctx, s);
        });
    });
    if p.secciones.is_empty() {
        tabla_simple(ctx, filas, calcs)
    } else {
        tablas_secciones(ctx, filas, calcs)
    }
}

fn tabla_simple(ctx: Ctx, filas: Arc<Vec<Miembro>>, calcs: Arc<Vec<Memo<CalcFila>>>) -> AnyView {
    let p = ctx.p;
    let cols = p.columnas;
    let col_inact = ctx.col_inact();
    let cuerpo = filas
        .iter()
        .enumerate()
        .map(|(f, m)| {
            let mid = m.id;
            let inact = ctx.inact_de(mid);
            let celdas = (0..cols.len())
                .map(|c| celda(ctx, f, c, m, calcs[f], if Some(c) == col_inact { inact.clone() } else { vec![] }))
                .collect_view();
            view! {
                <tr class={if m.activo { "" } else { "inactivo" }} data-mid=mid data-rango=util::norm_rango(m.grado()) draggable=arrastrable>
                    <td class="fijo col-n">{f + 1}</td>
                    <td class="fijo col-nombre" title=m.discord_id.clone().unwrap_or_default()>
                        <a class="link-perfil" href=format!("#/perfil?id={mid}")>{m.nombre.clone()}</a>
                        {col_inact.is_none().then(|| insignia(ctx, inact.clone(), m.nombre.clone()))}
                    </td>
                    <td class="col-grado">{m.grado().to_string()}</td>
                    {p.fija_fecha_ingreso.then(|| view! { <td class="col-grado">{valor_fijo(m)}</td> })}
                    {celdas}
                </tr>
            }
        })
        .collect_view();
    let totales = (0..cols.len()).map(|c| total(ctx, c, filas.clone(), calcs.clone())).collect_view();
    view! {
        <table class="hoja">
            <thead>
                <tr>
                    <th class="fijo col-n">"#"</th>
                    <th class="fijo col-nombre">"Miembro"</th>
                    <th>"Rango"</th>
                    {p.fija_fecha_ingreso.then(|| view! { <th>"Fecha ingreso"</th> })}
                    {cols.iter().map(|c| {
                        let clase = format!("{} {}", if super::es_num(c) { "num" } else { "" }, if c.tipo == TipoCol::Calculada { "th-calc" } else { "" });
                        view! { <th class=clase>{c.nombre}</th> }
                    }).collect_view()}
                </tr>
            </thead>
            <tbody>{cuerpo}</tbody>
            <tfoot>
                <tr>
                    <td class="fijo col-n"></td>
                    <td class="fijo col-nombre">"Total"</td>
                    <td></td>
                    {p.fija_fecha_ingreso.then(|| view! { <td></td> })}
                    {totales}
                </tr>
            </tfoot>
        </table>
    }
    .into_any()
}

/// Varias tablas chicas lado a lado (una por especialización en Élites).
fn tablas_secciones(ctx: Ctx, filas: Arc<Vec<Miembro>>, calcs: Arc<Vec<Memo<CalcFila>>>) -> AnyView {
    let p = ctx.p;
    let cols = p.columnas;
    let col_inact = ctx.col_inact();
    view! {
        <div class="secciones-hoja">
            {p.secciones.iter().map(|s| {
                let indices: Vec<usize> = filas.iter().enumerate().filter(|(_, m)| s.valores.contains(&m.elite())).map(|(f, _)| f).collect();
                let cuerpo = if indices.is_empty() {
                    view! { <tr><td colspan=cols.len() + 2 class="vacio-chico">"Sin miembros"</td></tr> }.into_any()
                } else {
                    indices.iter().map(|&f| {
                        let m = &filas[f];
                        let mid = m.id;
                        let inact = ctx.inact_de(mid);
                        let celdas = (0..cols.len())
                            .map(|c| celda(ctx, f, c, m, calcs[f], if Some(c) == col_inact { inact.clone() } else { vec![] }))
                            .collect_view();
                        view! {
                            <tr class={if m.activo { "" } else { "inactivo" }} data-mid=mid data-rango=util::norm_rango(m.grado()) draggable=arrastrable>
                                <td class="col-nombre" title=m.discord_id.clone().unwrap_or_default()>
                                    <a class="link-perfil" href=format!("#/perfil?id={mid}")>{m.nombre.clone()}</a>
                                    {col_inact.is_none().then(|| insignia(ctx, inact.clone(), m.nombre.clone()))}
                                </td>
                                <td class="col-grado" title=nombre_elite(m.elite()).unwrap_or("")>{m.elite().to_string()}</td>
                                {celdas}
                            </tr>
                        }
                    }).collect_view().into_any()
                };
                let totales = cols.iter().enumerate().map(|(c, col)| {
                    let filas_sec: Vec<i64> = indices.iter().map(|&f| filas[f].id).collect();
                    let num = col.tipo == TipoCol::Numero;
                    view! {
                        <td class="num" data-tcol=c>
                            {move || if num {
                                formato_num(ctx.celdas.with(|cs| filas_sec.iter().map(|id| cs.get(&(*id, c)).and_then(|r| r.valor.as_deref()).map(numero).unwrap_or(0.0)).sum()))
                            } else { String::new() }}
                        </td>
                    }
                }).collect_view();
                view! {
                    <section class="seccion-hoja">
                        <h4>{s.titulo}" "<span>{indices.len()}</span></h4>
                        <div class="seccion-tabla">
                            <table class="hoja compacta">
                                <thead>
                                    <tr>
                                        <th class="col-nombre">"Miembro"</th>
                                        <th>"Especialización"</th>
                                        {cols.iter().map(|c| view! { <th class={if super::es_num(c) { "num" } else { "" }}>{c.nombre}</th> }).collect_view()}
                                    </tr>
                                </thead>
                                <tbody>{cuerpo}</tbody>
                                <tfoot>
                                    <tr><td class="col-nombre">"Total"</td><td></td>{totales}</tr>
                                </tfoot>
                            </table>
                        </div>
                    </section>
                }
            }).collect_view()}
        </div>
    }
    .into_any()
}

/// Pie de una columna: suma (números y calculadas numéricas) o conteo por valor (calculadas de texto).
fn total(ctx: Ctx, c: usize, filas: Arc<Vec<Miembro>>, calcs: Arc<Vec<Memo<CalcFila>>>) -> AnyView {
    let col = &ctx.p.columnas[c];
    match col.tipo {
        TipoCol::Numero => view! {
            <td class="num" data-tcol=c>
                {move || formato_num(ctx.celdas.with(|cs| filas.iter().map(|m| cs.get(&(m.id, c)).and_then(|r| r.valor.as_deref()).map(numero).unwrap_or(0.0)).sum()))}
            </td>
        }
        .into_any(),
        TipoCol::Calculada if col.numerica => view! {
            <td class="num" data-tcol=c>
                {move || formato_num(calcs.iter().map(|m| m.with(|v| match &v[c] { Some(ValorCalc::Numero(n)) => *n, Some(ValorCalc::Texto(t)) => numero(t), None => 0.0 })).sum())}
            </td>
        }
        .into_any(),
        TipoCol::Calculada => view! {
            <td class="texto-corto" data-tcol=c>
                {move || {
                    let mut cuenta: Vec<(String, usize)> = vec![];
                    for m in calcs.iter() {
                        let v = m.with(|v| texto_calc(&v[c]));
                        if v.is_empty() {
                            continue;
                        }
                        match cuenta.iter_mut().find(|(k, _)| *k == v) {
                            Some(x) => x.1 += 1,
                            None => cuenta.push((v, 1)),
                        }
                    }
                    cuenta.iter().map(|(k, n)| format!("{} {n}", k.split(' ').next().unwrap_or(""))).collect::<Vec<_>>().join("  ")
                }}
            </td>
        }
        .into_any(),
        TipoCol::Texto => view! { <td class="num" data-tcol=c></td> }.into_any(),
    }
}

fn celda(ctx: Ctx, f: usize, c: usize, m: &Miembro, calc: Memo<CalcFila>, inact: Vec<crate::modelos::Inactividad>) -> AnyView {
    let col = &ctx.p.columnas[c];
    let mid = m.id;
    let es_sel = Memo::new(move |_| ctx.sel.get() == (f, c));
    let click = move |_: ev::MouseEvent| {
        if ctx.editando.get_untracked().is_some() {
            return;
        }
        ctx.sel.set((f, c));
        enfocar_hoja();
    };
    let dbl = move |_: ev::MouseEvent| empezar_edicion(ctx, f, c, None);
    if col.tipo == TipoCol::Calculada {
        let clase = if col.numerica { "celda calc num" } else { "celda calc texto-corto" };
        return view! {
            <td data-f=f data-c=c class={move || if es_sel.get() { format!("{clase} sel") } else { clase.to_string() }}
                title="Se calcula solo" on:click=click on:dblclick=dbl>
                {move || calc.with(|v| texto_calc(&v[c]))}
            </td>
        }
        .into_any();
    }
    let reg = Memo::new(move |_| ctx.celdas.with(|cs| cs.get(&(mid, c)).map(|r| (r.valor.clone(), r.bloqueado))));
    let es_ed = Memo::new(move |_| ctx.editando.get() == Some(Edicion { f, c }));
    let texto = col.tipo == TipoCol::Texto;
    let base = format!("celda {}{}", if texto { "texto" } else { "num" }, if ctx.editable() { "" } else { " solo-lectura" });
    let con_ins = !inact.is_empty();
    let clase = move || {
        let bloq = reg.with(|r| r.as_ref().map(|x| x.1).unwrap_or(false));
        format!(
            "{base}{}{}{}{}",
            if bloq { " bloqueada" } else { "" },
            if con_ins { " con-inact" } else { "" },
            if es_sel.get() { " sel" } else { "" },
            if es_ed.get() { " editando" } else { "" }
        )
    };
    let title = move || {
        reg.with(|r| match r {
            Some((_, true)) => "Celda bloqueada".to_string(),
            Some((Some(v), false)) if texto => v.clone(),
            _ => String::new(),
        })
    };
    let nombre = m.nombre.clone();
    view! {
        <td data-f=f data-c=c class=clase title=title on:click=click on:dblclick=dbl>
            {move || if es_ed.get() {
                input_edicion(ctx, c).into_any()
            } else {
                view! {
                    {insignia(ctx, inact.clone(), nombre.clone())}
                    {move || reg.with(|r| r.as_ref().and_then(|x| x.0.clone()).unwrap_or_default())}
                }
                .into_any()
            }}
        </td>
    }
    .into_any()
}

// ------------------------------------------------------------------ edición

fn input_edicion(ctx: Ctx, c: usize) -> impl IntoView {
    let col = &ctx.p.columnas[c];
    view! {
        <input type="text" inputmode={if col.tipo == TipoCol::Numero { "decimal" } else { "text" }}
            list=(!col.opciones.is_empty()).then(|| format!("op-{}", col.clave))
            prop:value=ctx.texto_ed.get_untracked()
            on:input=move |e| ctx.texto_ed.set(valor(&e))
            on:keydown=move |e: ev::KeyboardEvent| {
                match e.key().as_str() {
                    "Enter" => { e.prevent_default(); terminar(ctx, true, Some((1, 0))); }
                    "Tab" => { e.prevent_default(); terminar(ctx, true, Some((0, if e.shift_key() { -1 } else { 1 }))); }
                    "Escape" => { e.prevent_default(); terminar(ctx, false, None); }
                    _ => {}
                }
                e.stop_propagation();
            }
            on:blur=move |_| terminar(ctx, true, None)/>
    }
}

pub(crate) fn empezar_edicion(ctx: Ctx, f: usize, c: usize, inicial: Option<String>) {
    if !ctx.editable() {
        aviso("Tu cuenta es de solo lectura.");
        return;
    }
    let col = &ctx.p.columnas[c];
    if col.tipo == TipoCol::Calculada {
        aviso(format!("\"{}\" se calcula solo.", col.nombre));
        return;
    }
    let Some(m) = ctx.fila(f) else { return };
    let r = ctx.reg_untracked(m.id, c);
    if r.as_ref().map(|r| r.bloqueado).unwrap_or(false) {
        aviso("Esta celda está bloqueada. Desbloqueala para modificarla.");
        return;
    }
    let con_inicial = inicial.is_some();
    ctx.sel.set((f, c));
    ctx.texto_ed.set(inicial.unwrap_or_else(|| r.and_then(|r| r.valor).unwrap_or_default()));
    ctx.editando.set(Some(Edicion { f, c }));
    spawn_local(async move {
        tras_dibujar().await;
        let inp = util::window()
            .document()
            .and_then(|d| d.query_selector("#hoja-cont td.editando input").ok().flatten())
            .and_then(|e| e.dyn_into::<web_sys::HtmlInputElement>().ok());
        if let Some(inp) = inp {
            let _ = inp.focus();
            if con_inicial {
                let n = inp.value().encode_utf16().count() as u32;
                let _ = inp.set_selection_range(n, n);
            } else {
                inp.select();
            }
        }
    });
}

/// Cierra la edición: guarda (si cambió) y opcionalmente mueve la selección.
fn terminar(ctx: Ctx, guardar_cambios: bool, mover: Option<(i32, i32)>) {
    let Some(ed) = ctx.editando.get_untracked() else { return };
    ctx.editando.set(None);
    let (f, c) = (ed.f, ed.c);
    let col = &ctx.p.columnas[c];
    let nuevo = ctx.texto_ed.get_untracked().trim().to_string();
    let anterior = ctx.fila(f).and_then(|m| ctx.reg_untracked(m.id, c)).and_then(|r| r.valor).unwrap_or_default();
    if guardar_cambios && nuevo != anterior {
        let numerica = col.tipo == TipoCol::Numero;
        if numerica && !nuevo.is_empty() && !parece_numero(&nuevo.replacen(',', ".", 1)) {
            error_numero(col);
        } else {
            let v = if nuevo.is_empty() {
                None
            } else if numerica {
                Some(nuevo.replacen(',', ".", 1))
            } else {
                Some(nuevo)
            };
            spawn_local(async move {
                guardar_valor(ctx, f, c, v).await;
            });
        }
    }
    if let Some((df, dc)) = mover {
        mover_sel(ctx, df, dc);
    }
    enfocar_hoja();
}

fn mover_sel(ctx: Ctx, df: i32, dc: i32) {
    let n = ctx.n_filas() as i32;
    let nc = ctx.p.columnas.len() as i32;
    ctx.sel.update(|(f, c)| {
        *f = (*f as i32 + df).clamp(0, (n - 1).max(0)) as usize;
        *c = (*c as i32 + dc).clamp(0, nc - 1) as usize;
    });
}

/// Teclado de la hoja (con la hoja enfocada, en modo Planilla y sin edición abierta).
pub(crate) fn tecla(ctx: Ctx, e: ev::KeyboardEvent) {
    if ctx.ver.get_untracked() || ctx.editando.get_untracked().is_some() || ctx.n_filas() == 0 {
        return;
    }
    let en_input = e
        .target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .and_then(|el| el.closest("input, select, textarea, button, a").ok().flatten())
        .is_some();
    if en_input {
        return;
    }
    let (f, c) = ctx.sel.get_untracked();
    let k = e.key();
    let mov = match k.as_str() {
        "ArrowUp" => Some((-1, 0)),
        "ArrowDown" => Some((1, 0)),
        "ArrowLeft" => Some((0, -1)),
        "ArrowRight" => Some((0, 1)),
        "Tab" => Some((0, if e.shift_key() { -1 } else { 1 })),
        _ => None,
    };
    if let Some((df, dc)) = mov {
        e.prevent_default();
        mover_sel(ctx, df, dc);
    } else if k == "Enter" || k == "F2" {
        e.prevent_default();
        empezar_edicion(ctx, f, c, None);
    } else if (e.ctrl_key() || e.meta_key()) && k.to_lowercase() == "b" {
        e.prevent_default();
        alternar_bloqueo(ctx);
    } else if (k == "Delete" || k == "Backspace") && ctx.editable() {
        e.prevent_default();
        if ctx.p.columnas[c].tipo == TipoCol::Calculada {
            return;
        }
        let Some(m) = ctx.fila(f) else { return };
        let r = ctx.reg_untracked(m.id, c);
        if r.as_ref().map(|r| r.bloqueado).unwrap_or(false) {
            aviso("Esta celda está bloqueada.");
            return;
        }
        if r.and_then(|r| r.valor).is_some() {
            spawn_local(async move {
                guardar_valor(ctx, f, c, None).await;
            });
        }
    } else if k.chars().count() == 1 && !e.ctrl_key() && !e.meta_key() && !e.alt_key() {
        e.prevent_default();
        empezar_edicion(ctx, f, c, Some(k));
    }
}

/// Desplaza la hoja para que la celda quede visible sin quedar tapada por las columnas/filas fijas.
fn mostrar_celda(ctx: Ctx, (f, c): (usize, usize)) {
    if ctx.ver.try_get_untracked().unwrap_or(true) {
        return;
    }
    let html = |e: Option<web_sys::Element>| e.and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok());
    let Some(hc) = html(util::window().document().and_then(|d| d.get_element_by_id("hoja-cont"))) else { return };
    let Some(td) = html(hc.query_selector(&format!("td[data-f=\"{f}\"][data-c=\"{c}\"]")).ok().flatten()) else { return };
    if !ctx.p.secciones.is_empty() {
        desplazar_a(&td, "nearest", false);
        return;
    }
    let Some(tabla) = hc.query_selector("table").ok().flatten() else { return };
    let (Some(col_nombre), Some(thead), Some(tfoot)) = (
        html(tabla.query_selector("thead .col-nombre").ok().flatten()),
        html(tabla.query_selector("thead").ok().flatten()),
        html(tabla.query_selector("tfoot").ok().flatten()),
    ) else {
        return;
    };
    let ancho_fijo = col_nombre.offset_left() + col_nombre.offset_width();
    let (alto_cab, alto_pie) = (thead.offset_height(), tfoot.offset_height());
    let (izq, arr) = (td.offset_left(), td.offset_top());
    let (der, aba) = (izq + td.offset_width(), arr + td.offset_height());
    if c == 0 {
        hc.set_scroll_left(0);
    } else if izq - ancho_fijo < hc.scroll_left() {
        hc.set_scroll_left(izq - ancho_fijo);
    } else if der > hc.scroll_left() + hc.client_width() {
        hc.set_scroll_left(der - hc.client_width());
    }
    if arr - alto_cab < hc.scroll_top() {
        hc.set_scroll_top(arr - alto_cab);
    } else if aba + alto_pie > hc.scroll_top() + hc.client_height() {
        hc.set_scroll_top(aba + alto_pie - hc.client_height());
    }
}

/// `el.scrollIntoView({ block, inline: 'nearest', behavior })`.
pub(crate) fn desplazar_a(el: &web_sys::Element, block: &str, suave: bool) {
    let o = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&o, &"block".into(), &block.into());
    let _ = js_sys::Reflect::set(&o, &"inline".into(), &"nearest".into());
    if suave {
        let _ = js_sys::Reflect::set(&o, &"behavior".into(), &"smooth".into());
    }
    if let Ok(f) = js_sys::Reflect::get(el, &"scrollIntoView".into()).and_then(|f| f.dyn_into::<js_sys::Function>()) {
        let _ = f.call1(el, &o);
    }
}
