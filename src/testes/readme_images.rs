//! Gera as imagens do README com os widgets de verdade (dados de exemplo), em vidro sobre um
//! papel de parede grafite, com luzes suaves:
//!
//!   cargo test readme -- --ignored --nocapture
//!
//! As imagens paradas vão direto para docs/images; os quadros das animações vão para
//! %TEMP%\widgets-readme (o packaging/readme_anim.py junta em .gif e .webp).

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::card::backdrop::Backdrop;
use crate::gfx::{self, Anchor, Canvas, Face, Image};
use crate::gfx::imgops::blur;
use crate::ui::theme::*;
use crate::widgets::claude::Claude;
use crate::widgets::github::GitHub;
use crate::widgets::media::Media;
use crate::widgets::pomodoro::Pomodoro;
use crate::widgets::system::System;
use crate::widgets::tempo::Tempo;
use crate::widgets::{Env, Kind, Layout, Mode};

/// escala das imagens (125%, como num notebook comum)
const S: f32 = 1.25;
const GLASS_TINT: f64 = 0.35;
const BLUR: f64 = 30.0;

fn docs() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs").join("images")
}

fn frames_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("widgets-readme").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Um fundo de manchas de luz suaves sobre uma cor de base, com um grão fino (para o degradê não
/// formar faixas): a base e as manchas (x e y do centro, de 0 a 1; o raio, em frações da
/// altura; a cor; a força).
struct Fundo {
    base: [f32; 3],
    spots: &'static [(f32, f32, f32, [f32; 3], f32)],
    grain: f32,
}

/// Grafite: quase preto azulado, com luzes discretas.
const GRAFITE: Fundo = Fundo {
    base: [14.0, 17.0, 26.0],
    spots: &[
        (0.08, 0.05, 0.75, [72.0, 82.0, 196.0], 0.62),
        (0.88, 0.18, 0.6, [124.0, 72.0, 178.0], 0.38),
        (0.95, 1.02, 0.7, [214.0, 118.0, 62.0], 0.42),
        (0.18, 1.0, 0.55, [38.0, 120.0, 142.0], 0.3),
    ],
    grain: 1.0,
};
fn mesh(w: u32, h: u32, f: &Fundo) -> Image {
    let mut img = Image::new(w, h);
    let (wf, hf) = (w as f32, h as f32);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / hf, y as f32 / hf);
            let mut c = f.base;
            for &(sx, sy, r, col, k) in f.spots {
                let (dx, dy) = (u - sx * wf / hf, v - sy);
                let a = k * (-(dx * dx + dy * dy) / (r * r)).exp();
                for i in 0..3 {
                    c[i] += (col[i] - c[i]) * a;
                }
            }
            // grão: um ruído fixo por pixel
            let mut n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)).wrapping_mul(1_274_126_177);
            n ^= n >> 13;
            let g = ((n & 0xff) as f32 / 255.0 - 0.5) * 2.0 * f.grain;
            let i = ((y * w + x) * 4) as usize;
            img.px[i] = (c[2] + g).clamp(0.0, 255.0) as u8;
            img.px[i + 1] = (c[1] + g).clamp(0.0, 255.0) as u8;
            img.px[i + 2] = (c[0] + g).clamp(0.0, 255.0) as u8;
            img.px[i + 3] = 255;
        }
    }
    img
}

/// O papel de parede das imagens: grafite, quase preto azulado, com luzes discretas (azul em
/// cima à esquerda, roxo à direita, âmbar e verde-água embaixo).
fn wallpaper(w: u32, h: u32) -> Image {
    mesh(w, h, &GRAFITE)
}

/// O conteúdo do widget (sem o vidro) e o raio dos cantos, em pixels.
fn content(kind: &dyn Kind, mode: Mode, cfg: &Value) -> (Image, f32) {
    content_at(kind, mode, cfg, S)
}

/// O mesmo, numa escala qualquer (as miniaturas das janelas são menores).
fn content_at(kind: &dyn Kind, mode: Mode, cfg: &Value, s: f32) -> (Image, f32) {
    let l = Layout::of(mode);
    let mut c = Canvas::new((l.w * s).round() as u32, (l.h * s).round() as u32, s);
    kind.draw(&mut c, mode, &Env { cfg, key: kind.key() });
    // a chuva do Tempo é desenhada por cima, à parte
    kind.overlay(&mut c, mode, 0.0, 0.0);
    (c.finish(), l.radius * s)
}

/// O widget `key` com os dados de exemplo do README (e as opções com que ele se desenha).
fn readme_sample(key: &str, mode: Mode) -> (Box<dyn Kind>, Value) {
    let cfg = empty_cfg();
    match key {
        "tempo" => (Box::new(Tempo::sample("inicio", 0, 0.0, mode)), cfg),
        "sistema" => (Box::new(System::sample()), cfg),
        "midia" => (Box::new(song(0, 0.0)), cfg),
        "github" => (Box::new(GitHub::sample(&cfg, &json!({}))), cfg),
        "pomodoro" => (Box::new(Pomodoro::new(&pomodoro_cfg())), pomodoro_cfg()),
        "bateria" => (Box::new(crate::widgets::battery::Battery::sample()), cfg),
        // o Clawd programando no notebook
        _ => (Box::new(Claude::sample_busy()), cfg),
    }
}

/// Os três tamanhos de um widget numa imagem: o grande à esquerda, o médio e o pequeno à direita.
fn trio(key: &str) -> Image {
    let gap = (WIDGET_GAP * S).round() as i32 + 8;
    let [(g, gr), (m, mr), (p, pr)] = [Mode::G, Mode::M, Mode::P].map(|mode| {
        let (kind, cfg) = readme_sample(key, mode);
        content(kind.as_ref(), mode, &cfg)
    });
    let margin = 48;
    let x2 = margin + g.w as i32 + gap;
    let (gh, mh, ph, mw) = (g.h as i32, m.h as i32, p.h as i32, m.w as i32);
    let (w, h) = ((x2 + mw + margin) as u32, (margin + gh.max(mh + gap + ph) + margin) as u32);
    let items = vec![
        Item { img: g, radius: gr, x: margin, y: margin },
        Item { img: m, radius: mr, x: x2, y: margin },
        Item { img: p, radius: pr, x: x2, y: margin + mh + gap },
    ];
    let wall = wallpaper(w, h);
    let bd = Backdrop::from_picture(&wall, BLUR, S);
    compose(&wall, &bd, &items, &[])
}

/// Uma janela do app (configurações ou boas-vindas) sobre o papel de parede, com a barra de
/// título do Windows 11 e o fundo "Mica" que a janela de verdade usa. `draw` desenha o conteúdo.
fn window_shot(title: &str, w: f32, h: f32, draw: impl FnOnce(&mut crate::ui::panel::Ui, &crate::ui::settings::View)) -> Image {
    use crate::ui::panel::{Anims, Ui, BASE, BASE_AMOUNT};
    use crate::ui::settings::View;
    let title_h = (32.0 * S).round() as u32;
    let (pw, ph) = ((w * S).round() as u32, (h * S).round() as u32);
    let margin = 64u32;
    let (ww, wh) = (pw + 2 * margin, ph + title_h + 2 * margin);
    let wall = wallpaper(ww, wh);
    let bd = Backdrop::from_picture(&wall, BLUR, S);
    let (wx, wy) = (margin as i32, margin as i32);
    let origin = (wx, wy + title_h as i32);

    // o fundo: o papel de parede desfocado, bem escurecido
    let mut region = bd.region(origin.0, origin.1, pw, ph, false);
    for px in region.px.chunks_exact_mut(3) {
        for (c, b) in px.iter_mut().zip([BASE.0, BASE.1, BASE.2]) {
            *c = (*c as f32 + (b as f32 - *c as f32) * BASE_AMOUNT).round() as u8;
        }
    }
    let bg = region.to_image();

    // o conteúdo, desenhado como a janela desenha
    let mut sh = crate::data::shared::Shared::new(empty_cfg(), json!({}), S);
    sh.backdrop = bd;
    sh.text_scale = 1.0;
    sh.tint = GLASS_TINT;
    // as imagens são as mesmas em qualquer PC: o vidro escuro, mesmo com o Windows no tema claro
    sh.light = false;
    let sh = sh;
    let render = |key: &'static str, mode: Mode, s: f32| {
        let (kind, cfg) = readme_sample(key, mode);
        Some(content_at(kind.as_ref(), mode, &cfg, s))
    };
    let view = View {
        sh: &sh,
        visible: crate::widgets::KEYS.to_vec(),
        modes: Default::default(),
        origin,
        render: &render,
        startup: true,
        update_status: String::new(),
        update_version: None,
        notify_access: crate::platform::notifications::Access::Allowed,
    };
    let mut c = Canvas::new(pw, ph, S);
    c.image(&bg, 0.0, 0.0);
    let mut anims = Anims::default();
    {
        let mut ui = Ui {
            c: &mut c,
            regions: Vec::new(),
            entries: Vec::new(),
            hover: None,
            pressed: None,
            focus: None,
            anims: &mut anims,
            animations: false,
            ox: 0.0,
            oy: 0.0,
            clip: (0.0, 0.0, w, h),
        };
        draw(&mut ui, &view);
    }
    let body = c.finish();

    // a barra de título fica da cor do alto do fundo (como o Windows pinta a da janela)
    let n = (bg.w * 6).min(bg.w * bg.h) as usize;
    let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
    for p in bg.px.chunks_exact(4).take(n) {
        b += p[0] as u64;
        g += p[1] as u64;
        r += p[2] as u64;
    }
    let n = n.max(1) as u64;
    let caption = Rgba::rgb((r / n) as u8, (g / n) as u8, (b / n) as u8);
    let mut win = Canvas::new(pw, ph + title_h, S);
    let (lw, th) = (w, title_h as f32 / S);
    win.fill_round_rect(0.0, 0.0, lw, th + 1.0, 0.0, caption);
    win.text(14.0, th / 2.0, title, Face::Regular, 12.0, WHITE.alpha(0.9), Anchor::LM, None);
    // minimizar, maximizar e fechar
    let glyph = WHITE.alpha(0.85);
    let cy = th / 2.0;
    let (x_min, x_max, x_close) = (lw - 3.0 * 46.0 + 23.0, lw - 2.0 * 46.0 + 23.0, lw - 46.0 + 23.0);
    win.line(&[(x_min - 5.0, cy), (x_min + 5.0, cy)], glyph, 1.0);
    win.stroke_round_rect(x_max - 5.0, cy - 5.0, x_max + 5.0, cy + 5.0, 1.0, glyph, 1.0);
    win.line(&[(x_close - 5.0, cy - 5.0), (x_close + 5.0, cy + 5.0)], glyph, 1.0);
    win.line(&[(x_close - 5.0, cy + 5.0), (x_close + 5.0, cy - 5.0)], glyph, 1.0);
    win.image(&body, 0.0, th);
    let window = win.finish();

    // a cena: sombra, a janela com os cantos arredondados e uma borda fina
    let mut c = Canvas::new(ww, wh, 1.0);
    c.image(&wall, 0.0, 0.0);
    let pad = 48.0;
    let (fw, fh) = (window.w as f32, window.h as f32);
    let radius = 8.0 * S;
    let mut sh = Canvas::new((fw + 2.0 * pad) as u32, (fh + 2.0 * pad) as u32, 1.0);
    sh.fill_round_rect(pad, pad + 14.0, pad + fw, pad + fh + 14.0, radius, Rgba(10, 6, 24, 110));
    let mut shadow = sh.finish();
    let (sw, shh) = (shadow.w, shadow.h);
    blur(&mut shadow.px, sw, shh, 4, 22.0);
    c.image(&shadow, wx as f32 - pad, wy as f32 - pad);
    c.push_round_clip(wx as f32, wy as f32, wx as f32 + fw, wy as f32 + fh, radius);
    c.image(&window, wx as f32, wy as f32);
    c.pop_clip();
    c.stroke_round_rect(wx as f32, wy as f32, wx as f32 + fw, wy as f32 + fh, radius, WHITE.alpha(0.14), 1.0);
    c.finish()
}

/// Um cartão pronto para pôr na cena: conteúdo, raio, posição.
struct Item {
    img: Image,
    radius: f32,
    x: i32,
    y: i32,
}

/// Uma legenda branca em cima de um cartão.
struct Label {
    text: String,
    x: f32,
    y: f32,
}

fn compose(wall: &Image, bd: &Backdrop, items: &[Item], labels: &[Label]) -> Image {
    let mut c = Canvas::new(wall.w, wall.h, 1.0);
    c.image(wall, 0.0, 0.0);
    for it in items {
        // sem sombra, como no app
        let glass = bd.glass(&it.img, it.radius, it.x, it.y, GLASS_TINT, crate::card::backdrop::GlassLook::default());
        c.image(&glass, it.x as f32, it.y as f32);
    }
    for l in labels {
        c.text(l.x, l.y, &l.text, Face::Semibold, 17.0, WHITE.alpha(0.92), Anchor::MS, None);
    }
    c.finish()
}

/// Prévia dos três tamanhos de cada widget em %TEMP%\widgets-previa (para conferir um ajuste de
/// desenho sem mexer nas imagens do README):
///
///   cargo test --release testes::readme_images::previa -- --ignored --exact
#[test]
#[ignore]
fn previa() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let dir = std::env::temp_dir().join("widgets-previa");
    std::fs::create_dir_all(&dir).unwrap();
    for key in ["bateria", "sistema", "tempo", "midia", "github", "pomodoro", "claude"] {
        save(&trio(key), &dir.join(format!("{key}.png")));
    }
    // os ícones dos aparelhos: grandes (para ver o desenho) e nos tamanhos em que aparecem
    use crate::widgets::vector::{glyph, Glyph};
    let mut c = Canvas::new(1000, 330, 1.0);
    c.fill_round_rect(0.0, 0.0, 1000.0, 330.0, 0.0, Rgba::rgb(40, 38, 58));
    for (i, g) in Glyph::ALL.into_iter().enumerate() {
        let x = 60.0 + i as f32 * 108.0;
        glyph(&mut c, g, x, 70.0, 96.0, FG);
        for (k, size) in [13.0f32, 17.0, 19.0].into_iter().enumerate() {
            glyph(&mut c, g, x - 30.0 + k as f32 * 30.0, 180.0, size * S, FG);
        }
        glyph(&mut c, g, x, 260.0, 17.0 * S * 2.0, FG);
    }
    save(&c.finish(), &dir.join("icones.png"));
    // num papel de parede de verdade, com o vidro de quem roda (PREVIA_FUNDO: a imagem;
    // PREVIA_CLARO=1: o vidro claro; PREVIA_DESFOQUE e PREVIA_ESCURECIMENTO: as opções)
    if let Ok(path) = std::env::var("PREVIA_FUNDO") {
        let picture = gfx::load_image(std::path::Path::new(&path)).expect("PREVIA_FUNDO: a imagem");
        let light = std::env::var("PREVIA_CLARO").is_ok_and(|v| v == "1");
        let number = |name: &str, default: f64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default);
        let (blur, tint) = (number("PREVIA_DESFOQUE", BLUR), number("PREVIA_ESCURECIMENTO", GLASS_TINT));
        for key in ["bateria", "sistema", "claude"] {
            save(&trio_over(key, &picture, light, blur, tint), &dir.join(format!("{key}-fundo.png")));
        }
    }
}

/// Como `trio`, sobre o canto de cima à direita de uma foto (esticada para 1920 × 1080, como numa
/// tela de notebook), com o vidro escuro ou claro e o desfoque e o escurecimento escolhidos.
fn trio_over(key: &str, picture: &Image, light: bool, blur: f64, tint: f64) -> Image {
    let gap = (WIDGET_GAP * S).round() as i32 + 8;
    let [(g, gr), (m, mr), (p, pr)] = [Mode::G, Mode::M, Mode::P].map(|mode| {
        let (kind, cfg) = readme_sample(key, mode);
        let l = Layout::of(mode);
        let mut c = Canvas::new((l.w * S).round() as u32, (l.h * S).round() as u32, S);
        c.light = light;
        kind.draw(&mut c, mode, &Env { cfg: &cfg, key: kind.key() });
        kind.overlay(&mut c, mode, 0.0, 0.0);
        (c.finish(), l.radius * S)
    });
    let margin = 48;
    let x2 = margin + g.w as i32 + gap;
    let (gh, mh, ph, mw) = (g.h as i32, m.h as i32, p.h as i32, m.w as i32);
    let (w, h) = ((x2 + mw + margin) as u32, (margin + gh.max(mh + gap + ph) + margin) as u32);
    let screen = gfx::resize(picture, 1920, 1080);
    let mut c = Canvas::new(w, h, 1.0);
    c.image(&screen, -(1920.0 - w as f32), -60.0);
    let wall = c.finish();
    let bd = Backdrop::from_picture(&wall, blur, S);
    let look = crate::card::backdrop::GlassLook { light };
    let mut c = Canvas::new(w, h, 1.0);
    c.image(&wall, 0.0, 0.0);
    for (img, radius, x, y) in [(g, gr, margin, margin), (m, mr, x2, margin), (p, pr, x2, margin + mh + gap)] {
        let glass = bd.glass(&img, radius, x, y, tint, look);
        c.image(&glass, x as f32, y as f32);
    }
    c.finish()
}

fn save(img: &Image, path: &PathBuf) {
    gfx::save_png(img, path).unwrap();
    println!("{}", path.display());
}

fn empty_cfg() -> Value {
    json!({"tempo": {}, "sistema": {}, "midia": {}, "github": {}, "pomodoro": {}, "app": {}})
}

fn pomodoro_cfg() -> Value {
    pomodoro_cfg_at(0.0)
}

/// Rodando: 13:27 para acabar o terceiro foco (menos `t` segundos), com dois focos já feitos hoje.
fn pomodoro_cfg_at(t: f64) -> Value {
    let today = crate::platform::win::local_time().iso_date();
    json!({"pomodoro": {
        "estado": {"fase": "foco", "ciclo": 2, "total": 1500.0, "fim": crate::platform::win::now() + 807.5 - t},
        "hoje": {"data": today, "pomodoros": 2, "minutos": 50}
    }, "app": {}})
}

/// Capas inventadas para as músicas de exemplo.
fn cover(n: usize) -> Arc<Image> {
    let mut a = Canvas::new(300, 300, 1.0);
    match n {
        0 => {
            // pôr do sol
            a.gradient_round_rect(0.0, 0.0, 300.0, 300.0, 0.0, &[(0.0, Rgba::rgb(58, 24, 112)), (0.55, Rgba::rgb(214, 64, 120)), (1.0, Rgba::rgb(255, 140, 66))], 0.0, 300.0);
            a.fill_circle(150.0, 170.0, 78.0, Rgba::rgb(255, 210, 92));
            for k in 0..6 {
                let y = 190.0 + k as f32 * 18.0;
                a.fill_round_rect(0.0, y, 300.0, y + 6.0 + k as f32, 0.0, Rgba::rgb(58, 24, 112));
            }
        }
        1 => {
            // mar à noite
            a.gradient_round_rect(0.0, 0.0, 300.0, 300.0, 0.0, &[(0.0, Rgba::rgb(10, 34, 92)), (0.6, Rgba::rgb(16, 120, 170)), (1.0, Rgba::rgb(64, 214, 200))], 0.0, 300.0);
            a.fill_circle(210.0, 80.0, 38.0, Rgba::rgb(236, 244, 255));
            for k in 0..4 {
                let y = 190.0 + k as f32 * 30.0;
                for i in 0..4 {
                    a.fill_circle(40.0 + i as f32 * 80.0, y + 60.0, 52.0, Rgba(255, 255, 255, 26 + 10 * k as u8));
                }
            }
        }
        2 => {
            // floresta com vaga-lumes
            a.gradient_round_rect(0.0, 0.0, 300.0, 300.0, 0.0, &[(0.0, Rgba::rgb(8, 40, 30)), (1.0, Rgba::rgb(30, 120, 70))], 0.0, 300.0);
            for (x, y, r) in [(40.0, 280.0, 110.0), (180.0, 300.0, 130.0), (290.0, 260.0, 90.0)] {
                a.fill_circle(x, y, r, Rgba::rgb(10, 56, 36));
            }
            for (x, y) in [(60.0, 70.0), (120.0, 120.0), (220.0, 60.0), (250.0, 150.0), (90.0, 180.0), (170.0, 90.0), (200.0, 200.0)] {
                a.fill_circle(x, y, 14.0, Rgba(255, 236, 90, 70));
                a.fill_circle(x, y, 5.0, Rgba::rgb(255, 240, 120));
            }
        }
        _ => {
            // rosa dos ventos
            a.gradient_round_rect(0.0, 0.0, 300.0, 300.0, 0.0, &[(0.0, Rgba::rgb(255, 120, 160)), (1.0, Rgba::rgb(190, 24, 70))], 0.0, 300.0);
            a.stroke_circle(150.0, 150.0, 92.0, WHITE.alpha(0.85), 5.0);
            a.stroke_circle(150.0, 150.0, 60.0, WHITE.alpha(0.5), 3.0);
            a.line(&[(150.0, 40.0), (150.0, 260.0)], WHITE.alpha(0.9), 5.0);
            a.line(&[(40.0, 150.0), (260.0, 150.0)], WHITE.alpha(0.9), 5.0);
            a.fill_circle(150.0, 150.0, 14.0, Rgba::rgb(255, 214, 160));
        }
    }
    Arc::new(a.finish())
}

const SONGS: [(&str, &str, f64, f64); 4] = [
    ("Sunset Drive", "Neon Avenue  ·  Night Shift", 96.0, 231.0),
    ("Maré Alta", "Lua Serena  ·  Litoral", 41.0, 198.0),
    ("Floresta Elétrica", "Os Vaga-lumes  ·  Verde Neon", 128.0, 244.0),
    ("Rosa dos Ventos", "Clara Duarte  ·  Bússola", 63.0, 207.0),
];

fn song(n: usize, extra: f64) -> Media {
    let (title, artist, pos, dur) = SONGS[n];
    Media::sample_song("spotify", title, artist, cover(n), &format!("capa{n}"), (pos + extra).min(dur), dur)
}

fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

#[test]
#[ignore]
fn readme() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let cfg = empty_cfg();

    // ---------- o ícone do app (o mesmo desenho do .ico e da bandeja) ----------
    save(&crate::ui::tray::icon_image(128), &docs().join("icone.png"));

    // ---------- capa: os seis widgets no pequeno, se mexendo ----------
    {
        let dir = frames_dir("capa");
        let (gap, margin) = (22, 44);
        let side = (crate::widgets::SMALL * S).round() as i32;
        let (cols, rows) = (3, 2);
        let (w, h) = ((2 * margin + cols * side + (cols - 1) * gap) as u32, (2 * margin + rows * side + (rows - 1) * gap) as u32);
        let wall = wallpaper(w, h);
        let bd = Backdrop::from_picture(&wall, BLUR, S);
        // 5,6 s em quadros de 40 ms; o Sistema oscila num ciclo inteiro, e o Tocando agora troca
        // de música e volta, para a volta do GIF não dar pulo
        let (frame_ms, total_ms) = (40u64, 5600u64);
        let fade = 0.56f64;
        // o Pomodoro de cada segundo, desenhado de uma vez: o relógio dele é o de verdade, e assim
        // não vira o minuto no meio do GIF (o anel anda tão pouco em 5 s que não faz falta)
        let pomodoro: Vec<(Image, f32)> = (0..=total_ms / 1000)
            .map(|sec| {
                let c = pomodoro_cfg_at(sec as f64);
                content(&Pomodoro::new(&c), Mode::P, &c)
            })
            .collect();
        let mut list = String::new();
        for (k, ms) in (0..total_ms).step_by(frame_ms as usize).enumerate() {
            let t = ms as f64 / 1000.0;
            let phase = t / (total_ms as f64 / 1000.0) * std::f64::consts::TAU;
            let media = if t < 2.2 {
                song(0, t)
            } else if t < 2.2 + fade {
                song(1, 0.0).fading_from(&song(0, 2.2), Mode::P, S, ((t - 2.2) / fade) as f32)
            } else if t < 5.6 - fade {
                song(1, t - 2.2 - fade)
            } else {
                song(0, 0.0).fading_from(&song(1, 5.6 - 2.2 - 2.0 * fade), Mode::P, S, ((t - (5.6 - fade)) / fade) as f32)
            };
            let system = System::sample_values([(0.30 + 0.16 * phase.sin()) as f32, (0.68 + 0.03 * (phase * 2.0).sin()) as f32, 0.54]);
            let cards: [Box<dyn Kind>; 5] = [
                Box::new(Tempo::sample_raining(4.0 + t as f32, Mode::P)),
                Box::new(system),
                Box::new(media),
                Box::new(GitHub::sample(&cfg, &json!({}))),
                Box::new(Claude::sample_growing_to(0.1, (0.46, 0.31), ms)),
            ];
            let mut cards: Vec<(Image, f32)> = cards.iter().map(|kind| content(kind.as_ref(), Mode::P, &cfg)).collect();
            cards.insert(4, pomodoro[t as usize].clone());
            let items: Vec<Item> = cards
                .into_iter()
                .enumerate()
                .map(|(i, (img, radius))| {
                    let (col, row) = (i as i32 % cols, i as i32 / cols);
                    Item { img, radius, x: margin + col * (side + gap), y: margin + row * (side + gap) }
                })
                .collect();
            gfx::save_png(&compose(&wall, &bd, &items, &[]), &dir.join(format!("{k:03}.png"))).unwrap();
            list.push_str(&format!("{k:03}.png {frame_ms}\n"));
        }
        std::fs::write(dir.join("frames.txt"), list).unwrap();
        println!("{}", dir.display());
    }

    // ---------- um widget por imagem, nos três tamanhos ----------
    for key in ["github", "pomodoro", "claude"] {
        save(&trio(key), &docs().join(format!("{key}.png")));
    }

    // ---------- o Clawd: o que ele faz, uma cena depois da outra, e na barra de tarefas ----------
    clawd_scenes(&cfg);
    clawd_on_the_taskbar(&cfg);

    // ---------- janelas: configurações e boas-vindas ----------
    for page in ["aparencia", "widgets"] {
        let img = window_shot("Configurações dos widgets", crate::ui::settings::W, crate::ui::settings::H, |ui, view| {
            let mut st = crate::ui::settings::SettingsState::new(page);
            crate::ui::settings::draw(&mut st, ui, view);
        });
        save(&img, &docs().join(format!("config-{}.png", if page == "widgets" { "galeria" } else { page })));
    }
    {
        let img = window_shot("Bem-vindo aos widgets", crate::ui::prompt::WELCOME_W, crate::ui::prompt::WELCOME_H, |ui, view| {
            let mut st = crate::ui::prompt::WelcomeState::new(&empty_cfg(), crate::widgets::KEYS, true, true);
            crate::ui::prompt::draw_welcome(&mut st, ui, view);
        });
        save(&img, &docs().join("boas-vindas.png"));
    }

    // ---------- área de trabalho ----------
    {
        let gap = (WIDGET_GAP * S).round() as i32;
        let (top, margin) = (48, 48);
        let w = 2 * margin + 2 * (320.0 * S) as i32 + gap;
        let right = w - margin - (320.0 * S) as i32;
        let left = right - gap - (320.0 * S) as i32;
        let column = |x: i32, cards: Vec<(Box<dyn Kind>, Mode, Value)>| {
            let mut y = top;
            let mut out = Vec::new();
            for (kind, mode, c) in cards {
                let (img, radius) = content(kind.as_ref(), mode, &c);
                let h = img.h as i32;
                out.push(Item { img, radius, x, y });
                y += h + gap;
            }
            (out, y)
        };
        let (mut items, y1) = column(
            right,
            vec![
                (Box::new(Tempo::sample("inicio", 0, 0.0, Mode::G)), Mode::G, cfg.clone()),
                (Box::new(System::sample()), Mode::M, cfg.clone()),
                (Box::new(Claude::sample()), Mode::M, cfg.clone()),
            ],
        );
        let (more, y2) = column(
            left,
            vec![
                (Box::new(GitHub::sample(&cfg, &json!({}))), Mode::G, cfg.clone()),
                (Box::new(song(0, 0.0)), Mode::M, cfg.clone()),
                (Box::new(Pomodoro::new(&pomodoro_cfg())), Mode::M, pomodoro_cfg()),
            ],
        );
        items.extend(more);
        let h = y1.max(y2) - gap + margin;
        let wall = wallpaper(w as u32, h as u32);
        let bd = Backdrop::from_picture(&wall, BLUR, S);
        save(&compose(&wall, &bd, &items, &[]), &docs().join("desktop.png"));
    }

    // ---------- tamanhos: pequeno, médio e grande ----------
    {
        let rows: Vec<Vec<(Box<dyn Kind>, Mode)>> = vec![
            vec![
                (Box::new(Tempo::sample("inicio", 0, 0.0, Mode::P)), Mode::P),
                (Box::new(Tempo::sample("inicio", 0, 0.0, Mode::M)), Mode::M),
                (Box::new(Tempo::sample("inicio", 0, 0.0, Mode::G)), Mode::G),
            ],
            vec![(Box::new(System::sample()), Mode::P), (Box::new(System::sample()), Mode::M), (Box::new(System::sample_flipped(None, Mode::G)), Mode::G)],
        ];
        let (margin, gap) = (60, 56);
        let mut items = Vec::new();
        let mut y = 0;
        let mut width = 0;
        for row in rows {
            let imgs: Vec<(Image, f32)> = row.iter().map(|(k, m)| content(k.as_ref(), *m, &cfg)).collect();
            let row_h = imgs.iter().map(|i| i.0.h as i32).max().unwrap() + 2 * margin;
            let mut x = margin;
            for (img, radius) in imgs {
                let (iw, ih) = (img.w as i32, img.h as i32);
                items.push(Item { img, radius, x, y: y + (row_h - ih) / 2 });
                x += iw + gap;
            }
            width = width.max(x - gap + margin);
            y += row_h;
        }
        let wall = wallpaper(width as u32, y as u32);
        let bd = Backdrop::from_picture(&wall, BLUR, S);
        save(&compose(&wall, &bd, &items, &[]), &docs().join("tamanhos.png"));
    }

    // ---------- Tempo navegável ----------
    {
        let views: [(Box<dyn Kind>, Mode, &str); 3] = [
            (Box::new(Tempo::sample("inicio", 0, 0.0, Mode::G)), Mode::G, "Início"),
            (Box::new(Tempo::sample("detalhes", 0, 0.0, Mode::G)), Mode::G, "Detalhes de agora"),
            (Box::new(Tempo::sample("dia3", 0, 0.0, Mode::G)), Mode::G, "Um dia da semana"),
        ];
        let (margin, gap, label_h) = (48, 44, 40);
        let mut items = Vec::new();
        let mut labels = Vec::new();
        let mut x = margin;
        let mut h = 0;
        for (kind, mode, label) in views {
            let (img, radius) = content(kind.as_ref(), mode, &cfg);
            let (iw, ih) = (img.w as i32, img.h as i32);
            labels.push(Label { text: label.into(), x: (x + iw / 2) as f32, y: (margin + label_h - 14) as f32 });
            items.push(Item { img, radius, x, y: margin + label_h });
            x += iw + gap;
            h = h.max(margin + label_h + ih + margin);
        }
        let wall = wallpaper((x - gap + margin) as u32, h as u32);
        let bd = Backdrop::from_picture(&wall, BLUR, S);
        save(&compose(&wall, &bd, &items, &labels), &docs().join("tempo-navegavel.png"));
    }

    // ---------- Sistema: valores e processos ----------
    {
        let views: [(Box<dyn Kind>, Mode, &str); 3] = [
            (Box::new(System::sample_flipped(None, Mode::P)), Mode::P, "Pequeno"),
            (Box::new(System::sample_flipped(Some(1), Mode::P)), Mode::P, "Clique num anel"),
            (Box::new(System::sample_flipped(Some(0), Mode::M)), Mode::M, "Médio, mostrando a CPU"),
        ];
        let (margin, gap, label_h) = (48, 44, 40);
        let mut items = Vec::new();
        let mut labels = Vec::new();
        let mut x = margin;
        let mut h = 0;
        for (kind, mode, label) in views {
            let (img, radius) = content(kind.as_ref(), mode, &cfg);
            let (iw, ih) = (img.w as i32, img.h as i32);
            labels.push(Label { text: label.into(), x: (x + iw / 2) as f32, y: (margin + label_h - 14) as f32 });
            items.push(Item { img, radius, x, y: margin + label_h });
            x += iw + gap;
            h = h.max(margin + label_h + ih + margin);
        }
        let wall = wallpaper((x - gap + margin) as u32, h as u32);
        let bd = Backdrop::from_picture(&wall, BLUR, S);
        save(&compose(&wall, &bd, &items, &labels), &docs().join("sistema-processos.png"));
    }

    // ---------- animação: Tocando agora trocando de música ----------
    {
        let dir = frames_dir("musica");
        let (iw, ih) = ((320.0 * S).round() as u32, 0);
        let _ = ih;
        let probe = content(&song(0, 0.0), Mode::M, &cfg).0;
        let margin = 36;
        let (w, h) = (iw + 2 * margin, probe.h + 2 * margin);
        let wall = wallpaper(w * 3, h * 3); // um pedaço calmo do degradê
        let wall = crop(&wall, w, h, w as i32, h as i32);
        let bd = Backdrop::from_picture(&wall, BLUR, S);
        let frame = |n: usize, extra: f64| {
            let (img, radius) = content(&song(n, extra), Mode::M, &cfg);
            compose(&wall, &bd, &[Item { img, radius, x: margin as i32, y: margin as i32 }], &[])
        };
        let mut k = 0;
        let mut list = String::new();
        for n in 0..SONGS.len() {
            // tocando: a barra anda
            for step in 0..6 {
                let path = dir.join(format!("{k:03}.png"));
                gfx::save_png(&frame(n, step as f64 * 4.0), &path).unwrap();
                list.push_str(&format!("{k:03}.png 380\n"));
                k += 1;
            }
            // troca de música, como no widget: a capa e o nome trocam na hora e as cores do fundo
            // passam devagar da capa anterior para a nova
            let next = (n + 1) % SONGS.len();
            for step in 1..=9 {
                let t = step as f32 / 10.0;
                let m = song(next, 0.0).fading_from(&song(n, 24.0), Mode::M, S, t);
                let (img, radius) = content(&m, Mode::M, &cfg);
                let path = dir.join(format!("{k:03}.png"));
                gfx::save_png(&compose(&wall, &bd, &[Item { img, radius, x: margin as i32, y: margin as i32 }], &[]), &path).unwrap();
                list.push_str(&format!("{k:03}.png 60\n"));
                k += 1;
            }
        }
        std::fs::write(dir.join("frames.txt"), list).unwrap();
        println!("{}", dir.display());
    }

    // ---------- ilha flutuante: as três formas e a animação ----------
    {
        let info = crate::widgets::IslandInfo {
            title: SONGS[0].0.into(),
            artist: SONGS[0].1.into(),
            app: "Spotify".into(),
            art: Some(cover(0)),
            colors: [Rgba::rgb(255, 170, 90), Rgba::rgb(244, 96, 150)],
            playing: true,
            position: SONGS[0].2,
            duration: SONGS[0].3,
            can_prev: true,
            can_toggle: true,
            can_next: true,
            can_seek: true,
            volume: Some(0.62),
            volume_hud: 0.0,
        };
        // imagem parada: parada, com o mouse em cima e aberta
        let shapes = crate::app::island::readme_shapes(&info, S);
        let labels = ["Parada", "Com o mouse em cima", "Aberta, com um clique"];
        let (margin, label_h, gap) = (40i32, 34i32, 26i32);
        let width = shapes.iter().map(|i| i.w as i32).max().unwrap() + 2 * margin;
        let height = shapes.iter().map(|i| i.h as i32 + label_h + gap).sum::<i32>() + 2 * margin - gap;
        let wall = wallpaper(width as u32, height as u32);
        let mut c = Canvas::new(width as u32, height as u32, 1.0);
        c.image(&wall, 0.0, 0.0);
        let mut y = margin;
        for (img, label) in shapes.iter().zip(labels) {
            c.text(width as f32 / 2.0, (y + label_h - 12) as f32, label, Face::Semibold, 16.0, WHITE.alpha(0.92), Anchor::MS, None);
            y += label_h;
            c.image(img, ((width - img.w as i32) / 2) as f32, y as f32);
            y += img.h as i32 + gap;
        }
        save(&c.finish(), &docs().join("ilha.png"));

        // animação: o cartão vira ilha, estica, abre, recolhe e volta para o lugar
        let dir = frames_dir("ilha");
        let (w, h) = (820u32, 400u32);
        let wall = wallpaper(w, h);
        let bd = Backdrop::from_picture(&wall, BLUR, S);
        let (card_img, radius) = content(&song(0, 0.0), Mode::M, &cfg);
        let (cx, cy) = ((w - 40 - card_img.w) as i32, (h - 40 - card_img.h) as i32);
        let card_geo = (cx as f32, cy as f32, card_img.w as f32, card_img.h as f32, radius);
        // o cartão como aparece na tela: a ilha se transforma nele (e a partir dele)
        let face = bd.glass(&card_img, radius, cx, cy, GLASS_TINT, crate::card::backdrop::GlassLook::default());
        let with_card = compose(&wall, &bd, &[Item { img: card_img, radius, x: cx, y: cy }], &[]);
        let frames = crate::app::island::readme_frames(&info, card_geo, &face, (w as f32 / 2.0, 14.0), S);
        let mut list = String::new();
        for (k, (pill, ms)) in frames.into_iter().enumerate() {
            let img = match pill {
                None => with_card.clone(),
                Some((img, (x, y))) => {
                    let mut c = Canvas::new(w, h, 1.0);
                    c.image(&wall, 0.0, 0.0);
                    c.image(&img, x as f32, y as f32);
                    c.finish()
                }
            };
            gfx::save_png(&img, &dir.join(format!("{k:03}.png"))).unwrap();
            list.push_str(&format!("{k:03}.png {ms}\n"));
        }
        std::fs::write(dir.join("frames.txt"), list).unwrap();
        println!("{}", dir.display());
    }

    // ---------- animação: mudando de tamanho ----------
    {
        let dir = frames_dir("tamanhos");
        let modes = [Mode::P, Mode::M, Mode::G, Mode::P];
        let imgs: Vec<(Image, f32)> = modes.iter().map(|&m| content(&Tempo::sample("inicio", 0, 0.0, m), m, &cfg)).collect();
        let margin = 40;
        let (w, h) = (imgs.iter().map(|i| i.0.w).max().unwrap() + 2 * margin, imgs.iter().map(|i| i.0.h).max().unwrap() + 2 * margin);
        let wall = wallpaper(w, h);
        let bd = Backdrop::from_picture(&wall, BLUR, S);
        let mut k = 0;
        let mut list = String::new();
        let mut push = |img: Image, ms: u32, list: &mut String| {
            gfx::save_png(&img, &dir.join(format!("{k:03}.png"))).unwrap();
            list.push_str(&format!("{k:03}.png {ms}\n"));
            k += 1;
        };
        for pair in imgs.windows(2) {
            let ((old, r0), (new, r1)) = (&pair[0], &pair[1]);
            push(compose(&wall, &bd, &[Item { img: old.clone(), radius: *r0, x: margin as i32, y: margin as i32 }], &[]), 1300, &mut list);
            // como o cartão faz: cresce preso no canto, um desenho sumindo e o outro aparecendo
            for step in 1..=10 {
                let t = step as f32 / 10.0;
                let e = ease_in_out(t);
                let cw = (old.w as f32 + (new.w as f32 - old.w as f32) * e).round() as u32;
                let ch = (old.h as f32 + (new.h as f32 - old.h as f32) * e).round() as u32;
                let place = |card: &Image| {
                    let mut layer = Image::new(cw, ch);
                    layer.over(card, 0, 0);
                    layer
                };
                let fade = ease_in_out(((t - 0.1) / 0.7).clamp(0.0, 1.0));
                let layer = Image::blend(&place(old), &place(new), fade);
                let radius = r0 + (r1 - r0) * e;
                push(compose(&wall, &bd, &[Item { img: layer, radius, x: margin as i32, y: margin as i32 }], &[]), 30, &mut list);
            }
        }
        std::fs::write(dir.join("frames.txt"), list).unwrap();
        println!("{}", dir.display());
    }

    island_feeds_images();
}

/// Uma galeria de pílulas da ilha sobre o papel de parede: cada uma com a legenda em cima, em
/// `cols` colunas. `items`: (legenda, nome do exemplo em `outside::samples`, forma).
fn island_sheet(items: &[(&str, &str, crate::widgets::IslandForm)], cols: usize) -> Image {
    use crate::widgets::island_ui;
    use crate::widgets::outside;
    let samples = outside::samples();
    let (margin, label_h, gap_x, gap_y) = (36.0f32, 26.0f32, 30.0f32, 22.0f32);
    let cell_w = items.iter().map(|i| island_ui::size(i.2).w).fold(0.0, f32::max);
    let rows: Vec<&[(&str, &str, crate::widgets::IslandForm)]> = items.chunks(cols).collect();
    let row_h: Vec<f32> = rows.iter().map(|r| r.iter().map(|i| island_ui::size(i.2).h).fold(0.0, f32::max) + label_h).collect();
    let w = 2.0 * margin + cols as f32 * cell_w + (cols - 1) as f32 * gap_x;
    let h = 2.0 * margin + row_h.iter().sum::<f32>() + (rows.len() - 1) as f32 * gap_y;
    let (pw, ph) = ((w * S).round() as u32, (h * S).round() as u32);
    let wall = wallpaper(pw, ph);
    let mut c = Canvas::new(pw, ph, S);
    c.image_px(&wall, 0.0, 0.0, pw as f32, ph as f32, 1.0);
    let mut y = margin;
    for (r, row) in rows.iter().enumerate() {
        for (k, (label, name, form)) in row.iter().enumerate() {
            let (_, kind, cfg) = samples.iter().find(|s| s.0 == *name).unwrap_or_else(|| panic!("sem o exemplo {name}"));
            let island_ui::FormSize { w: iw, h: ih, radius: ir } = island_ui::size(*form);
            let x = margin + k as f32 * (cell_w + gap_x) + (cell_w - iw) / 2.0;
            c.text(x + 6.0, y + label_h - 9.0, label, Face::Semibold, 12.5, WHITE.alpha(0.88), Anchor::LS, None);
            let top = y + label_h;
            for (e, a) in [(6.0, 22u8), (3.0, 40)] {
                c.fill_round_rect(x - e, top - e + 3.0, x + iw + e, top + ih + e + 3.0, ir + e, Rgba(0, 0, 0, a));
            }
            c.fill_round_rect(x, top, x + iw, top + ih, ir, Rgba::rgb(0, 0, 0));
            c.stroke_round_rect(x, top, x + iw, top + ih, ir, WHITE.with_a(26), 1.0 / S);
            c.push_round_clip(x, top, x + iw, top + ih, ir);
            kind.island_draw(&mut c, *form, (x, top, iw, ih), None, &Env { cfg, key: kind.key() });
            c.pop_clip();
        }
        y += row_h[r] + gap_y;
    }
    c.finish()
}

/// As imagens da ilha nova: os avisos do mundo lá fora e a ilha em repouso (com o modo foco).
fn island_feeds_images() {
    use crate::widgets::IslandForm::{Bubble, Compact, Large, Medium};
    let world = island_sheet(
        &[
            ("Bom dia, com o tempo", "bom dia", Medium),
            ("Pôr do sol daqui a pouco", "pôr do sol", Medium),
            ("Lua cheia esta noite", "lua cheia", Medium),
            ("A Estação Espacial passando", "iss chegando", Medium),
            ("O dólar disparou", "dólar subiu", Medium),
            ("Fim do expediente chegando", "expediente acabando", Medium),
        ],
        2,
    );
    save(&world, &docs().join("ilha-mundo.png"));
    let rest = island_sheet(
        &[
            ("Relógio", "repouso relogio", Compact),
            ("Linha do dia", "repouso dia", Compact),
            ("Próximo acontecimento", "repouso proximo", Compact),
            ("Tempo agora", "repouso tempo", Compact),
            ("Cotações", "repouso cotacoes", Compact),
            ("Foco do dia", "repouso foco", Compact),
            ("Última música", "repouso midia", Compact),
            ("Só uma gota", "repouso gota", Bubble),
            ("Modo foco", "modo foco", Medium),
            ("Aberta, com um clique", "repouso tempo", Large),
        ],
        2,
    );
    save(&rest, &docs().join("ilha-repouso.png"));
}

/// Só as imagens da ilha nova: cargo test --release island_feeds -- --ignored --nocapture
#[test]
#[ignore]
fn island_feeds() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    island_feeds_images();
}

/// Recorte w×h de uma imagem a partir de (x, y).
/// Uma cena do Clawd: a legenda, a animação e o widget a `t` (0 a 1) dela, `secs` segundos depois
/// de começar (a neve anda com o tempo), e as opções com que ele se desenha.
type ClawdScene<'a> = (&'static str, crate::widgets::clawd::Anim, Box<dyn Fn(f32, f32) -> Claude>, &'a Value);

/// Os quadros do clawd.gif: o Clawd grande, num cartão de vidro, fazendo cada coisa nova, uma
/// cena depois da outra, com a legenda em cima.
fn clawd_scenes(cfg: &Value) {
    use crate::widgets::clawd::{Anim, PACE};
    let xmas = json!({"claude": {"natal": "sempre"}, "app": {}});
    let scenes: Vec<ClawdScene> = vec![
        ("Programando no notebook", Anim::Type, Box::new(|t, _| Claude::sample_busy().using_tool("Edit", "src/widgets/clawd.rs").with_crab(Anim::Type, t)), cfg),
        ("Lendo o código, de Sherlock", Anim::Investigate, Box::new(|t, _| Claude::sample_sherlock().using_tool("Grep", "fn draw").with_crab(Anim::Investigate, t)), cfg),
        ("Pesquisando na web", Anim::Scout, Box::new(|t, _| Claude::sample_sherlock().using_tool("WebSearch", "").with_crab(Anim::Scout, t)), cfg),
        ("Planejando", Anim::Plan, Box::new(|t, _| Claude::sample_sherlock().with_crab(Anim::Plan, t)), cfg),
        ("Esperando um comando demorado", Anim::Wait, Box::new(|t, _| Claude::sample_busy().using_tool("Bash", "cargo test").with_crab(Anim::Wait, t)), cfg),
        ("Com ajudantes", Anim::Type, Box::new(|t, _| Claude::sample_busy().using_tool("Agent", "").with_crab(Anim::Type, t).with_helpers(2)), cfg),
        ("Ouvindo música", Anim::Music, Box::new(|t, _| Claude::sample().with_crab(Anim::Music, t)), cfg),
        ("No Natal", Anim::Wave, Box::new(|t, secs| Claude::sample().with_crab(Anim::Wave, t).snowing_for(secs)), &xmas),
        ("Cochilando", Anim::Snooze, Box::new(|t, _| Claude::sample_napping().with_crab(Anim::Snooze, t)), cfg),
    ];
    let dir = frames_dir("clawd");
    let (margin, label_h, frame_ms) = (36, 40, 60u64);
    // o cartão (em pontos) e o Clawd nele: de lado, com o notebook à direita da grade
    let (cw, ch, unit) = (300.0f32, 200.0f32, 10.0f32);
    let (pw, ph) = ((cw * S).round() as u32, (ch * S).round() as u32);
    let (w, h) = (pw + 2 * margin as u32, ph + 2 * margin as u32 + label_h as u32);
    let wall = wallpaper(w, h);
    let bd = Backdrop::from_picture(&wall, BLUR, S);
    let (mut k, mut list) = (0, String::new());
    for (label, anim, make, scfg) in &scenes {
        // cada cena por até 2,6 s, no ritmo de verdade da animação
        let total = anim.secs(PACE);
        let n = (total.min(2.6) * 1000.0 / frame_ms as f32) as usize;
        for f in 0..n {
            let secs = f as f32 * frame_ms as f32 / 1000.0;
            let kind = make((secs / total).min(0.999), secs);
            let mut c = Canvas::new(pw, ph, S);
            kind.draw_crab_alone(&mut c, cw / 2.0 - 34.0, ch / 2.0 + 12.0, unit, scfg);
            let items = [Item { img: c.finish(), radius: 24.0 * S, x: margin, y: margin + label_h }];
            let labels = [Label { text: (*label).into(), x: w as f32 / 2.0, y: (margin + label_h - 14) as f32 }];
            gfx::save_png(&compose(&wall, &bd, &items, &labels), &dir.join(format!("{k:03}.png"))).unwrap();
            list.push_str(&format!("{k:03}.png {frame_ms}\n"));
            k += 1;
        }
    }
    std::fs::write(dir.join("frames.txt"), list).unwrap();
    println!("{}", dir.display());
}

/// Os quadros do clawd-barra.gif: o Clawd em cima da barra de tarefas, ao lado do relógio,
/// programando, com o balão dizendo o que o Claude Code faz.
fn clawd_on_the_taskbar(cfg: &Value) {
    use crate::widgets::claude::{PERCH_H, PERCH_W};
    use crate::widgets::clawd::{Anim, PACE};
    let dir = frames_dir("barra");
    let (lw, lh, bar_h) = (440.0f32, 140.0f32, 48.0f32);
    let (w, h) = ((lw * S).round() as u32, (lh * S).round() as u32);
    let wall = wallpaper(w * 2, h * 3);
    let wall = crop(&wall, w, h, w as i32, (h * 2) as i32);
    let frame_ms = 60u64;
    let total = Anim::Type.secs(PACE);
    let (mut list, n) = (String::new(), (total.min(2.4) * 1000.0 / frame_ms as f32) as usize);
    let icons = [Rgba::rgb(0, 120, 212), Rgba::rgb(255, 185, 0), Rgba::rgb(16, 124, 16), Rgba::rgb(124, 92, 255)];
    for k in 0..n {
        let t = (k as f32 * frame_ms as f32 / 1000.0 / total).min(0.999);
        let kind = Claude::sample_busy().using_tool("Edit", "src/widgets/clawd.rs").with_crab(Anim::Type, t);
        let mut perch = Canvas::new((PERCH_W * S).round() as u32, (PERCH_H * S).round() as u32, S);
        kind.draw_perch(&mut perch, &Env { cfg, key: "claude" });
        let perch = perch.finish();
        let mut c = Canvas::new(w, h, S);
        c.image(&wall, 0.0, 0.0);
        // a barra de tarefas: escura, translúcida, com os ícones no meio e o relógio à direita
        let top = lh - bar_h;
        c.fill_round_rect(0.0, top, lw, lh, 0.0, Rgba(22, 22, 30, 236));
        c.fill_round_rect(0.0, top, lw, top + 1.0, 0.0, WHITE.alpha(0.08));
        for (i, col) in icons.iter().enumerate() {
            let x = lw / 2.0 - 110.0 + i as f32 * 40.0;
            c.fill_round_rect(x + 8.0, top + 12.0, x + 32.0, top + 36.0, 6.0, *col);
        }
        c.text(lw - 14.0, top + bar_h / 2.0 - 8.0, "14:32", Face::Regular, 11.5, FG, Anchor::RM, None);
        c.text(lw - 14.0, top + bar_h / 2.0 + 8.0, "13/11/2026", Face::Regular, 11.5, FG, Anchor::RM, None);
        // a janela do Clawd, como no app: o pé dela na borda de cima da barra, perto do relógio
        c.image(&perch, lw - PERCH_W - 10.0, top - PERCH_H);
        gfx::save_png(&c.finish(), &dir.join(format!("{k:03}.png"))).unwrap();
        list.push_str(&format!("{k:03}.png {frame_ms}\n"));
    }
    std::fs::write(dir.join("frames.txt"), list).unwrap();
    println!("{}", dir.display());
}

fn crop(img: &Image, w: u32, h: u32, x: i32, y: i32) -> Image {
    let mut out = Image::new(w, h);
    out.over(img, -x, -y);
    out
}

/// Folha de conferência: os cinco widgets nos três tamanhos (e algumas vistas extras), lado a
/// lado e alinhados pelo topo, para ver de uma vez se todos têm as mesmas medidas e se nada
/// fica cortado. Vai para %TEMP%\widgets-tamanhos.png:
///
///   cargo test sizes_sheet -- --ignored --nocapture
#[test]
#[ignore]
fn sizes_sheet() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let cfg = empty_cfg();
    let pomodoro = pomodoro_cfg();
    type Make = Box<dyn Fn(Mode) -> (Box<dyn Kind>, Value)>;
    let rows: Vec<(&str, Make)> = vec![
        ("Tempo", Box::new(|m| (Box::new(Tempo::sample("inicio", 0, 0.0, m)) as Box<dyn Kind>, empty_cfg()))),
        ("Tempo: condição longa", Box::new(|m| (Box::new(Tempo::sample_sky(1, 14.25, false, m)) as Box<dyn Kind>, empty_cfg()))),
        ("Tempo: detalhes",Box::new(|m| (Box::new(Tempo::sample("detalhes", 0, 0.0, m)) as Box<dyn Kind>, empty_cfg()))),
        ("Tempo: detalhes 2", Box::new(|m| (Box::new(Tempo::sample("detalhes", 1, 0.0, m)) as Box<dyn Kind>, empty_cfg()))),
        ("Tempo: detalhes 6", Box::new(|m| (Box::new(Tempo::sample("detalhes", 5, 0.0, m)) as Box<dyn Kind>, empty_cfg()))),
        ("Tempo: um dia", Box::new(|m| (Box::new(Tempo::sample("dia3", 0, 0.0, m)) as Box<dyn Kind>, empty_cfg()))),
        ("Sistema", Box::new(|m| (Box::new(System::sample_flipped(None, m)) as Box<dyn Kind>, empty_cfg()))),
        ("Sistema: virado", Box::new(|m| (Box::new(System::sample_flipped(Some(1), m)) as Box<dyn Kind>, empty_cfg()))),
        ("Tocando agora", Box::new(|_| (Box::new(song(0, 0.0)) as Box<dyn Kind>, empty_cfg()))),
        ("Tocando agora: nada", Box::new(|_| (Box::new(Media::sample_idle()) as Box<dyn Kind>, empty_cfg()))),
        ("GitHub", Box::new(|_| (Box::new(GitHub::sample(&empty_cfg(), &json!({}))) as Box<dyn Kind>, empty_cfg()))),
        ("Pomodoro", Box::new(move |_| (Box::new(Pomodoro::new(&pomodoro)) as Box<dyn Kind>, pomodoro.clone()))),
    ];
    let (margin, gap, label_w) = (40, 40, 220);
    let mut items = Vec::new();
    let mut labels = Vec::new();
    let mut y = margin;
    let mut width = 0;
    for (name, make) in &rows {
        let mut x = margin + label_w;
        let mut row_h = 0;
        for mode in Mode::ALL {
            let (kind, c) = make(mode);
            let (img, radius) = content(kind.as_ref(), mode, &c);
            let (iw, ih) = (img.w as i32, img.h as i32);
            items.push(Item { img, radius, x, y });
            x += iw + gap;
            row_h = row_h.max(ih);
        }
        labels.push(Label { text: name.to_string(), x: (margin + label_w / 2) as f32, y: (y + 24) as f32 });
        width = width.max(x - gap + margin);
        y += row_h + gap;
    }
    let _ = cfg;
    let wall = wallpaper(width as u32, (y - gap + margin) as u32);
    let bd = Backdrop::from_picture(&wall, BLUR, S);
    save(&compose(&wall, &bd, &items, &labels), &std::env::temp_dir().join("widgets-tamanhos.png"));
}

/// O widget Bateria nos três tamanhos, em vários estados (e no meio das animações), cada caso
/// numa imagem: grande à esquerda, médio e pequeno à direita.
///   MOCK_OUT=pasta cargo test battery_widget_images -- --ignored
#[test]
#[ignore]
fn battery_widget_images() {
    use crate::widgets::battery::Battery;
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let out = std::env::var("MOCK_OUT").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    std::fs::create_dir_all(&out).unwrap();
    let cfg = empty_cfg();
    let gap = (WIDGET_GAP * S).round() as i32;
    let cases = [
        ("bateria", Battery::sample as fn() -> Battery),
        ("bateria_carregando", Battery::sample_charging),
        ("bateria_baixa", Battery::sample_low),
        ("bateria_pc_de_mesa", Battery::sample_desktop),
        ("bateria_so_notebook", Battery::sample_alone),
        ("bateria_sem_nada", Battery::sample_nothing),
        ("bateria_ligando", || Battery::sample_plugging(260)),
        ("bateria_cheia", || Battery::sample_full(300)),
        ("bateria_mudando", || Battery::sample_changing(350)),
        ("bateria_rolando_1", || Battery::sample_rolling(60)),
        ("bateria_rolando_2", || Battery::sample_rolling(140)),
        ("bateria_rolando_3", || Battery::sample_rolling(260)),
    ];
    for (name, make) in cases {
        let (g, gr) = content(&make(), Mode::G, &cfg);
        let (m, mr) = content(&make(), Mode::M, &cfg);
        let (p, pr) = content(&make(), Mode::P, &cfg);
        let x2 = 40 + g.w as i32 + gap;
        let (gh, mh, ph, mw) = (g.h as i32, m.h as i32, p.h as i32, m.w as i32);
        let (w, h) = ((x2 + mw + 40) as u32, (40 + gh.max(mh + gap + ph) + 40) as u32);
        let items = vec![Item { img: g, radius: gr, x: 40, y: 40 }, Item { img: m, radius: mr, x: x2, y: 40 }, Item { img: p, radius: pr, x: x2, y: 40 + mh + gap }];
        let wall = wallpaper(w, h);
        let bd = Backdrop::from_picture(&wall, BLUR, S);
        let path = out.join(format!("{name}.png"));
        gfx::save_png(&compose(&wall, &bd, &items, &[]), &path).unwrap();
        println!("{}", path.display());
    }
}

/// O widget "Uso do Claude" nos três tamanhos (uso normal, perto do limite e ainda sem
/// conectar), cada caso numa imagem: grande à esquerda, médio e pequeno à direita.
///   MOCK_OUT=pasta cargo test claude_widget_images -- --ignored
#[test]
#[ignore]
fn claude_widget_images() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let out = std::env::var("MOCK_OUT").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    std::fs::create_dir_all(&out).unwrap();
    let cfg = empty_cfg();
    let gap = (WIDGET_GAP * S).round() as i32;
    use crate::widgets::clawd::Anim;
    let cases = [
        ("claude", Claude::sample as fn() -> Claude),
        ("claude_limite", Claude::sample_limit),
        ("claude_conectar", Claude::sample_unlinked),
        ("claude_lendo", Claude::sample_reading),
        ("claude_trabalhando", Claude::sample_busy),
        // o Clawd 2.0: o café, de Sherlock, ouvindo música e no limite atingido
        ("claude_cafe", || Claude::sample_busy().with_crab(Anim::Coffee, 0.55)),
        ("claude_sherlock", || Claude::sample_sherlock().with_crab(Anim::Investigate, 0.4)),
        ("claude_musica", || Claude::sample().with_crab(Anim::Music, 0.3)),
        ("claude_volto_logo", || Claude::sample_ko().with_crab(Anim::Read, 0.1)),
    ];
    for (name, make) in cases {
        let (g, gr) = content(&make(), Mode::G, &cfg);
        let (m, mr) = content(&make(), Mode::M, &cfg);
        let (p, pr) = content(&make(), Mode::P, &cfg);
        let x2 = 40 + g.w as i32 + gap;
        let (gh, mh, ph, mw) = (g.h as i32, m.h as i32, p.h as i32, m.w as i32);
        let (w, h) = ((x2 + mw + 40) as u32, (40 + gh.max(mh + gap + ph) + 40) as u32);
        let items = vec![Item { img: g, radius: gr, x: 40, y: 40 }, Item { img: m, radius: mr, x: x2, y: 40 }, Item { img: p, radius: pr, x: x2, y: 40 + mh + gap }];
        let wall = wallpaper(w, h);
        let bd = Backdrop::from_picture(&wall, BLUR, S);
        let path = out.join(format!("{name}.png"));
        gfx::save_png(&compose(&wall, &bd, &items, &[]), &path).unwrap();
        println!("{}", path.display());
    }
}


/// Quadros da animação do "Uso do Claude": os arcos subindo até passar de 90% e o pulso da
/// ponta, a cada 40 ms (para montar um GIF).
///   MOCK_OUT=pasta cargo test claude_widget_anim -- --ignored
#[test]
#[ignore]
fn claude_widget_anim() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let out = std::env::var("MOCK_OUT").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir()).join("anim");
    std::fs::create_dir_all(&out).unwrap();
    let cfg = empty_cfg();
    let gap = (WIDGET_GAP * S).round() as i32;
    let mut wall = None;
    for (k, ms) in (0..=2200u64).step_by(40).enumerate() {
        let (g, gr) = content(&Claude::sample_growing(0.35, ms), Mode::G, &cfg);
        let (m, mr) = content(&Claude::sample_growing(0.35, ms), Mode::M, &cfg);
        let (p, pr) = content(&Claude::sample_growing(0.35, ms), Mode::P, &cfg);
        let x2 = 40 + g.w as i32 + gap;
        let (gh, mh, ph, mw) = (g.h as i32, m.h as i32, p.h as i32, m.w as i32);
        let (w, h) = ((x2 + mw + 40) as u32, (40 + gh.max(mh + gap + ph) + 40) as u32);
        let items = vec![Item { img: g, radius: gr, x: 40, y: 40 }, Item { img: m, radius: mr, x: x2, y: 40 }, Item { img: p, radius: pr, x: x2, y: 40 + mh + gap }];
        let (wall, bd) = wall.get_or_insert_with(|| {
            let wall = wallpaper(w, h);
            let bd = Backdrop::from_picture(&wall, BLUR, S);
            (wall, bd)
        });
        gfx::save_png(&compose(wall, bd, &items, &[]), &out.join(format!("{k:03}.png"))).unwrap();
    }
    println!("{}", out.display());
}
