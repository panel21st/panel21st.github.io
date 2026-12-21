//! Anuncios: banner, firma, sanitizado del cuerpo HTML y modal de lectura (compartido por Inicio, Anuncios,
//! Notificaciones y el Creador de anuncios).
//!
//! Mejora: el HTML se limpia con `ammonia` (lista blanca estricta) al MOSTRARLO, así que aunque alguien guarde HTML
//! malicioso directo en la base, nunca se ejecuta.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use leptos::prelude::*;

use crate::modelos::{Anuncio, Miembro};
use crate::ui::retrato::retrato_de;
use crate::util::{fecha_media, parse_ts, ts_es};

/// Fondos del banner: (clave, nombre, degradé).
pub const FONDOS_ANUNCIO: [(&str, &str, [&str; 3]); 8] = [
    ("carmesi", "Carmesí", ["#4a0f1f", "#8f2a45", "#c2577a"]),
    ("azul", "Azul", ["#0b1a45", "#1e40af", "#3b82f6"]),
    ("verde", "Verde", ["#062b19", "#166534", "#22c55e"]),
    ("violeta", "Violeta", ["#22053d", "#5b21b6", "#8b5cf6"]),
    ("dorado", "Dorado", ["#3d2205", "#92580e", "#e3a92b"]),
    ("turquesa", "Turquesa", ["#042a2a", "#0f766e", "#2dd4bf"]),
    ("naranja", "Naranja", ["#3f1405", "#b4400f", "#f97316"]),
    ("grafito", "Grafito", ["#0f1117", "#2b3040", "#545b70"]),
];

pub fn degradado(fondo: &str) -> String {
    let c = FONDOS_ANUNCIO.iter().find(|f| f.0 == fondo).unwrap_or(&FONDOS_ANUNCIO[0]).2;
    format!("linear-gradient(135deg, {} 0%, {} 55%, {} 100%)", c[0], c[1], c[2])
}

/// Foto aceptable para el fondo del banner.
pub fn foto_segura(u: &str) -> bool {
    // `http://127.0.0.1:` solo existe en el entorno local de pruebas (dev/).
    (u.starts_with("https://") || u.starts_with("blob:") || u.starts_with("data:image/") || u.starts_with("http://127.0.0.1:"))
        && !u.chars().any(|c| c.is_whitespace() || matches!(c, '\'' | '"' | '(' | ')' | '<' | '>' | '\\'))
}

/// Tamaño del banner.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tam {
    Normal,
    Grande,
    Inicio,
}

#[component]
pub fn Banner(anuncio: Anuncio, #[prop(default = Tam::Normal)] tam: Tam, #[prop(optional)] extra: Option<AnyView>) -> impl IntoView {
    let foto = anuncio.foto.clone().filter(|f| foto_segura(f));
    let estilo = match &foto {
        Some(f) => format!("background: url('{f}') center 30% / cover no-repeat"),
        None => format!("background: {}", degradado(&anuncio.fondo)),
    };
    let clase = format!(
        "anuncio-banner{}{}",
        match tam {
            Tam::Grande => " grande",
            Tam::Inicio => " inicio",
            Tam::Normal => "",
        },
        if foto.is_some() { " con-foto" } else { "" }
    );
    let titulo = if anuncio.titulo.trim().is_empty() { "Título del anuncio".to_string() } else { anuncio.titulo.clone() };
    view! {
        <div class=clase style=estilo>
            <span class="anuncio-banner-marca" aria-hidden="true">"21"</span>
            {(!anuncio.etiqueta.is_empty()).then(|| view! { <span class="anuncio-banner-etiqueta">{anuncio.etiqueta.clone()}</span> })}
            <strong class="anuncio-banner-titulo">{titulo}</strong>
            {(!anuncio.bajada.is_empty()).then(|| view! { <span class="anuncio-banner-bajada">{anuncio.bajada.clone()}</span> })}
            {extra}
        </div>
    }
}

/// Firma del autor: escudo de la Comandancia o retrato + nombre del miembro.
#[component]
pub fn Firma(
    anuncio: Anuncio,
    miembros: Arc<HashMap<i64, Miembro>>,
    ids_bu: Arc<HashSet<i64>>,
    #[prop(optional)] chica: bool,
) -> impl IntoView {
    let clase = if chica { "anc-firma chica" } else { "anc-firma" };
    match anuncio.autor_miembro {
        None => view! {
            <span class=clase>
                <span class="anc-firma-foto escudo"><img src="img/logo-21.png" alt=""/></span>
                <span class="anc-firma-txt"><strong>"Comandancia 21st"</strong><small>"Legión 21st"</small></span>
            </span>
        }
        .into_any(),
        Some(id) => match miembros.get(&id) {
            Some(m) => {
                let r = retrato_de(m, &ids_bu);
                let extra = [m.grado().to_string(), if m.es_elite() { m.elite().to_string() } else { String::new() }]
                    .into_iter()
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                view! {
                    <span class=clase>
                        <span class="anc-firma-foto"><img src=r.src alt="" decoding="async"/></span>
                        <span class="anc-firma-txt"><strong>{m.nombre.clone()}</strong><small>{extra}</small></span>
                    </span>
                }
                .into_any()
            }
            None => view! { <span class=clase><span class="anc-firma-txt"><strong>{anuncio.autor_nombre.clone()}</strong></span></span> }.into_any(),
        },
    }
}

const ETIQUETAS: [&str; 39] = [
    "p", "br", "div", "span", "b", "strong", "i", "em", "u", "s", "strike", "del", "h2", "h3", "h4", "ul", "ol", "li",
    "blockquote", "a", "hr", "img", "font", "sub", "sup", "code", "pre", "small", "mark", "center", "table", "thead",
    "tbody", "tr", "td", "th", "h1", "h5", "h6",
];
const ESTILOS: [&str; 27] = [
    "color", "background-color", "font-size", "font-weight", "font-style", "font-family", "text-align", "text-decoration",
    "text-transform", "line-height", "letter-spacing", "text-shadow", "margin", "margin-top", "margin-bottom", "margin-left",
    "margin-right", "padding", "padding-top", "padding-bottom", "padding-left", "padding-right", "border", "border-radius",
    "width", "max-width", "vertical-align",
];

fn estilo_seguro(estilo: &str) -> String {
    estilo
        .split(';')
        .filter_map(|d| {
            let (k, v) = d.split_once(':')?;
            let (k, v) = (k.trim().to_lowercase(), v.trim());
            let vl = v.to_lowercase();
            let ok = (ESTILOS.contains(&k.as_str()) || k.starts_with("border-") || k == "opacity")
                && !vl.contains("url(")
                && !vl.contains("expression")
                && !vl.contains("javascript:")
                && !vl.contains("@import")
                && !v.contains('\\');
            ok.then(|| format!("{k}: {v}"))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// ¿El cuerpo es HTML con formato (o texto plano de los anuncios viejos)?
pub fn es_html(cuerpo: &str) -> bool {
    let l = cuerpo.to_lowercase();
    ETIQUETAS.iter().any(|t| l.contains(&format!("<{t}>")) || l.contains(&format!("<{t} ")) || l.contains(&format!("<{t}/")))
}

/// Limpia el HTML de un anuncio con la misma lista blanca que el original.
pub fn limpiar_html(cuerpo: &str) -> String {
    let etiquetas: HashSet<&str> = ETIQUETAS.into_iter().collect();
    let mut b = ammonia::Builder::default();
    b.tags(etiquetas)
        .clean_content_tags(["script", "style", "iframe", "object", "embed", "svg", "math", "form", "template", "noscript", "textarea", "select", "button"].into_iter().collect())
        .generic_attributes(["style"].into_iter().collect())
        .add_tag_attributes("a", ["href"])
        .add_tag_attributes("img", ["src", "alt"])
        .add_tag_attributes("font", ["color"])
        .url_schemes(["https", "http"].into_iter().collect())
        .link_rel(Some("noopener noreferrer"))
        .set_tag_attribute_value("a", "target", "_blank")
        .set_tag_attribute_value("img", "loading", "lazy")
        .attribute_filter(|el, attr, valor| match (el, attr) {
            (_, "style") => {
                let s = estilo_seguro(valor);
                (!s.is_empty()).then(|| s.into())
            }
            ("img", "src") => valor.starts_with("https://").then(|| valor.into()),
            ("font", "color") => {
                let v = valor.trim_start_matches('#');
                (v.len() >= 3 && v.len() <= 20 && v.chars().all(|c| c.is_ascii_alphanumeric())).then(|| valor.into())
            }
            _ => Some(valor.into()),
        });
    b.clean(cuerpo).to_string()
}

/// HTML para mostrar el cuerpo: sanitizado, o texto plano con links y saltos de línea.
pub fn cuerpo_html(cuerpo: &str) -> String {
    if es_html(cuerpo) {
        return limpiar_html(cuerpo);
    }
    let mut out = String::new();
    for (i, linea) in cuerpo.split('\n').enumerate() {
        if i > 0 {
            out.push_str("<br>");
        }
        for (j, pal) in linea.split(' ').enumerate() {
            if j > 0 {
                out.push(' ');
            }
            if (pal.starts_with("https://") || pal.starts_with("http://")) && crate::util::url_segura(&pal.replacen("http://", "https://", 1)) {
                let e = crate::util::esc(pal);
                out.push_str(&format!(r#"<a href="{e}" target="_blank" rel="noopener noreferrer">{e}</a>"#));
            } else {
                out.push_str(&crate::util::esc(pal));
            }
        }
    }
    out
}

/// Texto plano para vistas previas (2 líneas en Inicio, etc.).
pub fn texto_plano(cuerpo: &str) -> String {
    if !es_html(cuerpo) {
        return cuerpo.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    let limpio = ammonia::Builder::empty().clean(&cuerpo.replace("<br", "\n<br").replace("</p>", "</p>\n").replace("</div>", "</div>\n").replace("</li>", "</li>\n")).to_string();
    let t = limpio.replace("&nbsp;", " ").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn fecha_anuncio(a: &Anuncio) -> String {
    ts_es(&a.creado_en).map(|d| fecha_media(d.date())).unwrap_or_default()
}

/// Abre el anuncio en un modal grande.
pub fn abrir_anuncio(a: Anuncio, miembros: Arc<HashMap<i64, Miembro>>, ids_bu: Arc<HashSet<i64>>) {
    let titulo = a.titulo.clone();
    crate::ui::abrir_modal(titulo, "modal-anuncio", move || {
        let editado = a.editado_en.as_deref().and_then(parse_ts).is_some();
        let fecha = format!("{}{}", fecha_anuncio(&a), if editado { " · editado" } else { "" });
        view! {
            <Banner anuncio=a.clone() tam=Tam::Grande/>
            <div class="anuncio-ampliado-meta">
                <Firma anuncio=a.clone() miembros=miembros.clone() ids_bu=ids_bu.clone()/>
                <span>{fecha}</span>
            </div>
            <div class="anuncio-cuerpo" inner_html=cuerpo_html(&a.cuerpo)></div>
        }
        .into_any()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saneado() {
        let malo = r#"<p onclick="x()">Hola <script>alert(1)</script><a href="javascript:alert(1)">a</a>
            <img src="http://x/a.png" onerror="y()"><span style="color:red; background:url(javascript:z)">t</span>
            <iframe src="https://e"></iframe><b>ok</b></p>"#;
        let l = limpiar_html(malo);
        for prohibido in ["script", "onclick", "onerror", "javascript", "iframe", "url(", "http://x"] {
            assert!(!l.contains(prohibido), "quedó {prohibido}: {l}");
        }
        assert!(l.contains("<b>ok</b>"));
        assert!(l.contains("color: red"));
        let link = limpiar_html(r#"<a href="https://discord.gg/x">d</a>"#);
        assert!(link.contains(r#"href="https://discord.gg/x""#) && link.contains("noopener") && link.contains(r#"target="_blank""#));
    }

    #[test]
    fn texto_simple() {
        assert!(!es_html("Hola\nmundo <3"));
        let h = cuerpo_html("Hola <3\nhttps://discord.gg/abc");
        assert!(h.contains("&lt;3") && h.contains("<br>") && h.contains(r#"href="https://discord.gg/abc""#));
        assert_eq!(texto_plano("<p>Uno</p><p>Dos&nbsp;tres</p>"), "Uno Dos tres");
    }

    #[test]
    fn fotos() {
        assert!(foto_segura("https://abc.supabase.co/storage/v1/object/public/anuncios/a.webp"));
        assert!(!foto_segura("https://x/a.png') ; background:url(javascript:1"));
        assert!(!foto_segura("javascript:alert(1)"));
    }
}
