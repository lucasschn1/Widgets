//! Desenho: Direct2D (formas com bordas suaves), DirectWrite (texto com as fontes do Windows)
//! e WIC (imagens). Tudo é desenhado numa `Canvas` em memória e vira uma `Image` com alfa
//! pré-multiplicado (BGRA), que é o formato que as janelas transparentes do Windows usam.
//!
//! As coordenadas são "lógicas" (96 dpi); a canvas multiplica pela escala `s` do monitor.
//!
//! Na pasta: `drawing` (formas e ícones reaproveitados), `imgops` (desfoque e recortes à mão),
//! `output` e `gpu` (como o quadro chega à tela: pela CPU ou pela placa de vídeo), `meter` (o
//! medidor de desempenho do app aberto), `wallcolor` (os widgets na cor do papel de parede) e
//! `lighttheme` (o tema claro).

pub mod drawing;
pub mod imgops;
pub mod output;
pub mod meter;
pub mod wallcolor;
pub mod lighttheme;
pub mod gpu;

use std::cell::RefCell;
use std::collections::HashMap;

use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows_numerics::Vector2;

use crate::ui::theme::Rgba;

/// Imagem com alfa pré-multiplicado, em BGRA (4 bytes por pixel, linha a linha).
#[derive(Clone)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

impl Image {
    /// Uma imagem w×h toda transparente.
    pub fn new(w: u32, h: u32) -> Image {
        Image { w, h, px: vec![0; (w * h * 4) as usize] }
    }

    /// Copia `src` por cima desta imagem (composição "over"), com o canto em (x, y) pixels.
    pub fn over(&mut self, src: &Image, x: i32, y: i32) {
        for sy in 0..src.h as i32 {
            let dy = y + sy;
            if dy < 0 || dy >= self.h as i32 {
                continue;
            }
            for sx in 0..src.w as i32 {
                let dx = x + sx;
                if dx < 0 || dx >= self.w as i32 {
                    continue;
                }
                let si = ((sy as u32 * src.w + sx as u32) * 4) as usize;
                let alpha = src.px[si + 3] as u32;
                if alpha == 0 {
                    continue;
                }
                let di = ((dy as u32 * self.w + dx as u32) * 4) as usize;
                for channel in 0..4 {
                    let under = self.px[di + channel] as u32;
                    self.px[di + channel] = (src.px[si + channel] as u32 + under * (255 - alpha) / 255).min(255) as u8;
                }
            }
        }
    }

    /// Multiplica a imagem toda por `alpha` (0 a 1).
    pub fn fade(&mut self, alpha: f32) {
        let factor = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
        for value in self.px.iter_mut() {
            *value = ((*value as u32 * factor) >> 8) as u8;
        }
    }

    /// Mistura duas imagens do mesmo tamanho: (1 - t) * a + t * b.
    pub fn blend(a: &Image, b: &Image, t: f32) -> Image {
        let t = (t.clamp(0.0, 1.0) * 256.0) as u32;
        let px = a.px.iter().zip(&b.px).map(|(&from, &to)| ((from as u32 * (256 - t) + to as u32 * t) >> 8) as u8).collect();
        Image { w: a.w, h: a.h, px }
    }
}

/// A fonte de um texto.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Face {
    /// O texto dos widgets (e da ilha): a Geist, embutida, no peso normal, médio (botões e
    /// destaques) e em seminegrito (títulos).
    Regular,
    Medium,
    Semibold,
    /// O texto das janelas do app (configurações, perguntas, menus): a Inter, embutida, no peso
    /// normal e em seminegrito.
    UiRegular,
    UiSemibold,
    /// Os números dos widgets: a Geist, com os algarismos todos da mesma largura (como todo
    /// texto), no peso normal...
    Numbers,
    /// ... leve (os números grandes e os indicadores: o relógio do Pomodoro, as porcentagens no
    /// meio dos anéis)...
    NumbersLight,
    /// ... mais leve ainda (a temperatura de agora no Tempo, o maior número de todos)...
    NumbersExtraLight,
    /// ... e médio (os valores menores: as temperaturas de cada hora, as porcentagens das listas).
    NumbersMedium,
    Symbol,
    Icons,
}

/// Qual ponto do texto fica no (x, y) dado.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Anchor {
    /// (horizontal, vertical): l/m/r e a (topo da fonte) / m (meio do texto) / s (linha de base)
    LA,
    LM,
    LS,
    MA,
    MM,
    MS,
    RA,
    RM,
    RS,
}

impl Anchor {
    /// As duas letras da âncora: (horizontal 'l'/'m'/'r', vertical 'a'/'m'/'s').
    pub fn parts(self) -> (char, char) {
        match self {
            Anchor::LA => ('l', 'a'),
            Anchor::LM => ('l', 'm'),
            Anchor::LS => ('l', 's'),
            Anchor::MA => ('m', 'a'),
            Anchor::MM => ('m', 'm'),
            Anchor::MS => ('m', 's'),
            Anchor::RA => ('r', 'a'),
            Anchor::RM => ('r', 'm'),
            Anchor::RS => ('r', 's'),
        }
    }
}

/// As fábricas do Direct2D, do DirectWrite e do WIC, e o que se guarda delas (fontes e textos
/// medidos). Uma por thread (`with`).
pub struct Gfx {
    pub d2d: ID2D1Factory,
    pub dw: IDWriteFactory,
    pub wic: IWICImagingFactory,
    /// as fontes já criadas, por fonte e tamanho (em centésimos de pixel)
    formats: RefCell<HashMap<(Face, u32), IDWriteTextFormat>>,
    /// textos já medidos (measure): o mesmo texto, na mesma fonte e tamanho, é medido e
    /// desenhado várias vezes em cada quadro (largura, corte com "…", quebra de linhas) e em
    /// todos os quadros seguintes; montar o layout do DirectWrite é a parte cara
    layouts: RefCell<HashMap<LayoutKey, Measured>>,
    round: ID2D1StrokeStyle,
    icon_family: &'static str,
    /// algarismos de largura igual (o relógio não "treme" quando os números mudam)
    tabular: Option<IDWriteTypography>,
    /// as fontes embutidas no executável (None se o Windows não conseguir carregá-las)
    embedded: Option<IDWriteFontCollection>,
}

/// Um texto medido (em pixels).
#[derive(Clone)]
struct Measured {
    /// o layout pronto para desenhar
    layout: IDWriteTextLayout,
    width: f32,
    /// a distância do topo até a linha de base
    baseline: f32,
    /// o topo e a base da "tinta" em relação à linha de base
    ink_top: f32,
    ink_bottom: f32,
}

/// Qual texto medido é: o texto, a fonte e o tamanho em pixels (os bits do f32, exatos).
#[derive(Clone, PartialEq, Eq, Hash)]
struct LayoutKey {
    text: String,
    face: Face,
    px_bits: u32,
}

/// Quantos textos medidos ficam guardados, no máximo (passando disso, a lista recomeça: os textos
/// que mudam a cada segundo, como os números, iam enchendo para sempre).
const LAYOUTS: usize = 1500;

/// Liga ou desliga a lista de textos medidos (para a bancada comparar com e sem).
#[cfg(test)]
pub static LAYOUT_CACHE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// As fontes embutidas, as duas variáveis no peso e com a licença SIL Open Font License: a Inter
/// das janelas (res/fonts/OFL-Inter.txt) e a Geist dos widgets (OFL-Geist.txt).
static EMBEDDED: [&[u8]; 2] = [
    include_bytes!("../../res/fonts/Inter.ttf"),
    include_bytes!("../../res/fonts/Geist.ttf"),
];
/// As famílias embutidas: a dos widgets (texto e números) e a das janelas do app.
const WIDGET_FAMILY: &str = "Geist";
const UI_FAMILY: &str = "Inter";
/// A Inter sai a esta fração do tamanho pedido: as minúsculas dela são mais altas que as da
/// Segoe UI, para a qual os tamanhos e as larguras dos layouts foram feitos; assim o texto tem a
/// mesma altura aparente e ocupa o mesmo espaço.
const UI_SIZE_FIT: f32 = 0.95;
/// O mesmo para a Geist no texto dos widgets.
const WIDGET_SIZE_FIT: f32 = 0.95;

/// Coleção com as fontes destes arquivos, lidos da memória (sem instalar nada no Windows; o
/// DirectWrite guarda uma cópia dos bytes).
fn memory_collection(dw: &IDWriteFactory, files: &[&[u8]]) -> windows::core::Result<IDWriteFontCollection> {
    unsafe {
        let factory5: IDWriteFactory5 = dw.cast()?;
        let loader = factory5.CreateInMemoryFontFileLoader()?;
        factory5.RegisterFontFileLoader(&loader)?;
        let builder = factory5.CreateFontSetBuilder()?;
        for data in files {
            let file = loader.CreateInMemoryFontFileReference(dw, data.as_ptr() as *const _, data.len() as u32, None)?;
            builder.AddFontFile(&file)?;
        }
        let set = builder.CreateFontSet()?;
        factory5.CreateFontCollectionFromFontSet(&set)?.cast()
    }
}

thread_local! {
    static GFX: Gfx = Gfx::new().expect("Direct2D/DirectWrite indisponível");
}

/// Roda `f` com as fábricas de desenho (criadas uma vez por thread).
pub fn with<R>(f: impl FnOnce(&Gfx) -> R) -> R {
    GFX.with(f)
}

impl Gfx {
    fn new() -> windows::core::Result<Gfx> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            let round = d2d.CreateStrokeStyle(&props, None)?;
            let icon_family = if crate::platform::win::font_exists("SegoeIcons.ttf") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" };
            let tabular = dw.CreateTypography().ok().filter(|typography| {
                typography.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 }).is_ok()
            });
            let embedded = memory_collection(&dw, &EMBEDDED).ok();
            Ok(Gfx { d2d, dw, wic, formats: RefCell::new(HashMap::new()), layouts: RefCell::new(HashMap::new()), round, icon_family, tabular, embedded })
        }
    }

    /// A fonte `face` em `px` pixels (guardada depois da primeira vez).
    fn format(&self, face: Face, px: f32) -> IDWriteTextFormat {
        let key = (face, (px * 100.0).round() as u32);
        if let Some(saved) = self.formats.borrow().get(&key) {
            return saved.clone();
        }
        // uma família embutida, se for uma delas (senão, a do Windows com esse nome)
        let custom = |family: &'static str| {
            let name = wide(family);
            let (mut index, mut exists) = (0u32, windows::core::BOOL(0));
            let found = self.embedded.as_ref().filter(|collection| unsafe { collection.FindFamilyName(PCWSTR(name.as_ptr()), &mut index, &mut exists).is_ok() } && exists.as_bool());
            (family, found)
        };
        /// A família achada (e onde) com o peso `weight`.
        fn with_weight<'a>((family, found): (&'static str, Option<&'a IDWriteFontCollection>), weight: DWRITE_FONT_WEIGHT) -> (&'static str, DWRITE_FONT_WEIGHT, Option<&'a IDWriteFontCollection>) {
            (family, weight, found)
        }
        let (family, weight, collection): (&str, DWRITE_FONT_WEIGHT, Option<&IDWriteFontCollection>) = match face {
            Face::Regular => with_weight(custom(WIDGET_FAMILY), DWRITE_FONT_WEIGHT_NORMAL),
            Face::Medium => with_weight(custom(WIDGET_FAMILY), DWRITE_FONT_WEIGHT_MEDIUM),
            Face::Semibold => with_weight(custom(WIDGET_FAMILY), DWRITE_FONT_WEIGHT_SEMI_BOLD),
            Face::UiRegular => with_weight(custom(UI_FAMILY), DWRITE_FONT_WEIGHT_NORMAL),
            Face::UiSemibold => with_weight(custom(UI_FAMILY), DWRITE_FONT_WEIGHT_SEMI_BOLD),
            Face::Numbers => with_weight(custom(WIDGET_FAMILY), DWRITE_FONT_WEIGHT_NORMAL),
            Face::NumbersLight => with_weight(custom(WIDGET_FAMILY), DWRITE_FONT_WEIGHT_LIGHT),
            Face::NumbersExtraLight => with_weight(custom(WIDGET_FAMILY), DWRITE_FONT_WEIGHT_EXTRA_LIGHT),
            Face::NumbersMedium => with_weight(custom(WIDGET_FAMILY), DWRITE_FONT_WEIGHT_MEDIUM),
            Face::Symbol => ("Segoe UI Symbol", DWRITE_FONT_WEIGHT_NORMAL, None),
            Face::Icons => (self.icon_family, DWRITE_FONT_WEIGHT_NORMAL, None),
        };
        let family = wide(family);
        let px = match face {
            Face::Regular | Face::Medium | Face::Semibold => px * WIDGET_SIZE_FIT,
            Face::UiRegular | Face::UiSemibold => px * UI_SIZE_FIT,
            _ => px,
        };
        let format = unsafe {
            self.dw
                .CreateTextFormat(PCWSTR(family.as_ptr()), collection, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, px, w!("pt-br"))
                .expect("CreateTextFormat")
        };
        unsafe {
            let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        self.formats.borrow_mut().insert(key, format.clone());
        format
    }

    /// Mede um texto: (largura, distância do topo até a linha de base, topo e base da "tinta" em
    /// relação à linha de base), em pixels.
    fn measure(&self, text: &str, face: Face, px: f32) -> Measured {
        #[cfg(test)]
        if !LAYOUT_CACHE.load(std::sync::atomic::Ordering::Relaxed) {
            return self.measure_now(text, face, px);
        }
        let key = LayoutKey { text: text.to_string(), face, px_bits: px.to_bits() };
        if let Some(measured) = self.layouts.borrow().get(&key) {
            return measured.clone();
        }
        let measured = self.measure_now(text, face, px);
        let mut layouts = self.layouts.borrow_mut();
        if layouts.len() >= LAYOUTS {
            layouts.clear();
        }
        layouts.insert(key, measured.clone());
        measured
    }

    /// Mede de verdade (monta o layout do DirectWrite).
    fn measure_now(&self, text: &str, face: Face, px: f32) -> Measured {
        let format = self.format(face, px);
        let utf16: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self.dw.CreateTextLayout(&utf16, &format, 100_000.0, 0.0).expect("CreateTextLayout");
            if let (Some(typography), false) = (&self.tabular, matches!(face, Face::Icons | Face::Symbol)) {
                let _ = layout.SetTypography(typography, DWRITE_TEXT_RANGE { startPosition: 0, length: utf16.len() as u32 });
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            let _ = layout.GetMetrics(&mut metrics);
            let mut lines = [DWRITE_LINE_METRICS::default(); 1];
            let mut count = 0;
            let _ = layout.GetLineMetrics(Some(&mut lines), &mut count);
            let baseline = lines[0].baseline;
            let over = layout.GetOverhangMetrics().unwrap_or_default();
            // com altura máxima 0, a "caixa" do texto começa e termina no topo da linha
            let ink_top = -over.top - baseline;
            let ink_bottom = over.bottom - baseline;
            Measured { layout, width: metrics.widthIncludingTrailingWhitespace, baseline, ink_top, ink_bottom }
        }
    }
}

/// O texto em UTF-16 terminado em zero, como o Windows pede.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// O canto esquerdo e a linha de base de um texto medido (em pixels) com o ponto `anchor` em
/// (x, y).
fn text_origin(x: f32, y: f32, anchor: Anchor, measured: &Measured) -> (f32, f32) {
    let (horizontal, vertical) = anchor.parts();
    let left = match horizontal {
        'm' => x - measured.width / 2.0,
        'r' => x - measured.width,
        _ => x,
    };
    let base = match vertical {
        'a' => y + measured.baseline,
        'm' => y - (measured.ink_top + measured.ink_bottom) / 2.0,
        _ => y,
    };
    (left, base)
}

// ---------- gravação (a troca de tamanho) ----------

/// Um desenho gravado, em unidades lógicas (o que cada função da `Canvas` recebeu).
/// (`r` é o raio dos cantos; `g0` e `g1`, onde o degradê começa e termina.)
#[derive(Clone)]
pub enum Op {
    RRect { x0: f32, y0: f32, x1: f32, y1: f32, r: f32, fill: Fill },
    StrokeRRect { x0: f32, y0: f32, x1: f32, y1: f32, r: f32, color: Rgba, width: f32 },
    GradV { x0: f32, y0: f32, x1: f32, y1: f32, r: f32, stops: Vec<(f32, Rgba)>, g0: f32, g1: f32 },
    GradH { x0: f32, y0: f32, x1: f32, y1: f32, r: f32, stops: Vec<(f32, Rgba)>, g0: f32, g1: f32 },
    StrokeV { x0: f32, y0: f32, x1: f32, y1: f32, r: f32, top: Rgba, bottom: Rgba, width: f32 },
    Glow { x0: f32, y0: f32, x1: f32, y1: f32, r: f32, cx: f32, cy: f32, radius: f32, color: Rgba, width: f32, veil: f32 },
    Circle { cx: f32, cy: f32, r: f32, fill: Fill },
    StrokeCircle { cx: f32, cy: f32, r: f32, color: Rgba, width: f32 },
    Crescent { cx: f32, cy: f32, r: f32, cx2: f32, cy2: f32, r2: f32, fill: Fill },
    Radial { cx: f32, cy: f32, rx: f32, ry: f32, stops: Vec<(f32, Rgba)> },
    /// linha (com espessura) ou polígono preenchido (sem)
    Path { pts: Vec<(f32, f32)>, fill: Fill, width: Option<f32>, closed: bool },
    /// vários contornos preenchidos juntos, pela regra par-ímpar (os de dentro viram furos)
    Shape { parts: Vec<Vec<(f32, f32)>>, fill: Fill },
    Arc { cx: f32, cy: f32, r: f32, start: f32, end: f32, color: Rgba, width: f32 },
    Segments { segs: Vec<(f32, f32, f32, f32)>, color: Rgba, width: f32 },
    HLine { x0: f32, x1: f32, y: f32, color: Rgba },
    VLine { x: f32, y0: f32, y1: f32, color: Rgba },
    /// no retângulo (x, y, w, h); `sharp`: redimensionada com filtro de qualidade
    Image { img: Image, x: f32, y: f32, w: f32, h: f32, opacity: f32, sharp: bool },
    /// já cortado com "…", com o canto esquerdo e a linha de base
    Text { left: f32, base: f32, text: String, face: Face, size: f32, color: Rgba },
}

/// Um recorte arredondado.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub radius: f32,
}

/// Um desenho gravado com o recorte e a opacidade em que foi feito (as camadas abertas na
/// hora: cada desenho fica com as dele, sem depender da ordem).
#[derive(Clone)]
pub struct Rec {
    pub op: Op,
    pub clip: Option<Clip>,
    pub alpha: f32,
}

/// Uma camada aberta durante a gravação: um recorte arredondado, um retangular ou uma opacidade.
#[derive(Clone, Copy, Debug)]
enum Layer {
    Clip(Clip),
    Rect(f32, f32, f32, f32),
    Alpha(f32),
}

/// O que uma tela gravando guarda: os desenhos e as camadas abertas agora.
#[derive(Default)]
struct Recorder {
    ops: Vec<Rec>,
    layers: Vec<Layer>,
}

impl Recorder {
    /// Grava `op` com o recorte (a interseção dos abertos, com o raio do último arredondado) e
    /// a opacidade (o produto das abertas) de agora.
    fn push(&mut self, op: Op) {
        let (mut clip, mut alpha): (Option<Clip>, f32) = (None, 1.0);
        for layer in &self.layers {
            let (bounds, radius) = match *layer {
                Layer::Alpha(layer_alpha) => {
                    alpha *= layer_alpha;
                    continue;
                }
                Layer::Clip(Clip { x0, y0, x1, y1, radius }) => ((x0, y0, x1, y1), Some(radius)),
                Layer::Rect(x0, y0, x1, y1) => ((x0, y0, x1, y1), None),
            };
            clip = Some(match clip {
                None => Clip { x0: bounds.0, y0: bounds.1, x1: bounds.2, y1: bounds.3, radius: radius.unwrap_or(0.0) },
                Some(open) => Clip { x0: open.x0.max(bounds.0), y0: open.y0.max(bounds.1), x1: open.x1.min(bounds.2), y1: open.y1.min(bounds.3), radius: radius.unwrap_or(open.radius) },
            });
        }
        self.ops.push(Rec { op, clip, alpha });
    }
}

/// Corta o texto com "…" até caber em `max_px` (como o Python fazia).
fn fit_text(gfx: &Gfx, text: &str, face: Face, px: f32, max_px: Option<f32>) -> String {
    let Some(max_px) = max_px else { return text.to_string() };
    if gfx.measure(text, face, px).width <= max_px {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    // busca binária pelo maior prefixo que cabe junto com o "…"
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let candidate: String = chars[..mid].iter().collect::<String>() + "…";
        if gfx.measure(&candidate, face, px).width <= max_px {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let head: String = chars[..lo].iter().collect();
    head.trim_end_matches([' ', ',', '-', '·', '|']).to_string() + "…"
}

/// Como pintar uma forma: cor sólida ou degradê vertical (de `top` em y0 a `bottom` em y1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    Solid(Rgba),
    VGrad(f32, f32, Rgba, Rgba),
}

/// A cor no formato do Direct2D (de 0 a 1).
fn d2d_color(rgba: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: rgba.0 as f32 / 255.0, g: rgba.1 as f32 / 255.0, b: rgba.2 as f32 / 255.0, a: rgba.3 as f32 / 255.0 }
}

/// Quanto o canto "contínuo" se estende além do arco (0: o canto redondo comum; 0,6: o do
/// iOS e do macOS).
pub const CORNER_SMOOTHING: f32 = 0.6;
/// raios menores que isto (em pixels) ficam com o canto redondo comum: a diferença não aparece
const SMOOTH_MIN_PX: f32 = 6.0;

/// As medidas de um canto contínuo de raio `r` (pixels), sem passar de `budget` (metade do lado
/// menor): `p` é até onde ele vai ao longo de cada lado; a curva de entrada vai de `p` até
/// `p - a - b - c` (já `d` para dentro), o arco de raio `r` cobre o meio e a de saída é o espelho
/// da de entrada. (As contas são as do "corner smoothing" do Figma.)
#[derive(Clone, Copy, Debug, PartialEq)]
struct Corner {
    p: f32,
    a: f32,
    b: f32,
    c: f32,
    d: f32,
}

/// As medidas do canto contínuo de raio `r` (ver `Corner`).
fn corner(r: f32, budget: f32) -> Corner {
    let p = ((1.0 + CORNER_SMOOTHING) * r).min(budget);
    // sem espaço para tudo, o canto suaviza menos (no limite, vira o redondo comum)
    let sm = CORNER_SMOOTHING.min((budget / r - 1.0).max(0.0));
    let arc = 90.0 * (1.0 - sm);
    let arc_side = (arc / 2.0f32).to_radians().sin() * r * std::f32::consts::SQRT_2;
    let alpha = (90.0 - arc) / 2.0;
    let p34 = r * (alpha / 2.0f32).to_radians().tan();
    let beta = (45.0 * sm).to_radians();
    let c = p34 * beta.cos();
    let d = c * beta.tan();
    let b = (p - arc_side - c - d) / 3.0;
    Corner { p, a: 2.0 * b, b, c, d }
}

/// Retângulo arredondado com cantos contínuos, como os do macOS: a curvatura cresce aos poucos,
/// sem a "quina" onde a reta encontra o arco do canto redondo comum. Em pixels.
fn round_rect_geometry(gfx: &Gfx, rect: D2D_RECT_F, r: f32) -> ID2D1Geometry {
    let budget = ((rect.right - rect.left).min(rect.bottom - rect.top) / 2.0).max(0.0);
    let r = r.clamp(0.0, budget);
    unsafe {
        if r < SMOOTH_MIN_PX {
            return gfx.d2d.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect, radiusX: r, radiusY: r }).expect("geom").cast().unwrap();
        }
        let k = corner(r, budget);
        let path = gfx.d2d.CreatePathGeometry().expect("path");
        let sink = path.Open().expect("sink");
        // cada canto, no sentido horário: o ponto do canto, o sentido do lado que chega nele e o
        // do lado que sai dele (um ponto é `e` antes do canto no lado que chega e `f` adiante
        // no que sai)
        let corners = [
            ((rect.right, rect.top), (1.0, 0.0), (0.0, 1.0)),
            ((rect.right, rect.bottom), (0.0, 1.0), (-1.0, 0.0)),
            ((rect.left, rect.bottom), (-1.0, 0.0), (0.0, -1.0)),
            ((rect.left, rect.top), (0.0, -1.0), (1.0, 0.0)),
        ];
        for (i, &((kx, ky), (ux, uy), (vx, vy))) in corners.iter().enumerate() {
            let at = |e: f32, f: f32| v2(kx - ux * e + vx * f, ky - uy * e + vy * f);
            let start = at(k.p, 0.0);
            if i == 0 {
                sink.BeginFigure(start, D2D1_FIGURE_BEGIN_FILLED);
            } else {
                sink.AddLine(start);
            }
            let mid = k.p - k.a - k.b - k.c;
            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: at(k.p - k.a, 0.0), point2: at(k.p - k.a - k.b, 0.0), point3: at(mid, k.d) });
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: at(k.d, mid),
                size: D2D_SIZE_F { width: r, height: r },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: at(0.0, k.p - k.a - k.b), point2: at(0.0, k.p - k.a), point3: at(0.0, k.p) });
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        let _ = sink.Close();
        path.cast().unwrap()
    }
}

/// Um ponto no formato do Direct2D.
fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

/// Tela de desenho, em memória (`new`) ou direto na superfície da placa de vídeo de uma janela
/// (`on_target`). Coordenadas lógicas; `s` é a escala do monitor.
pub struct Canvas {
    rt: ID2D1RenderTarget,
    /// os pixels, na tela em memória (None: desenhando na placa de vídeo)
    bmp: Option<IWICBitmap>,
    pub w: u32,
    pub h: u32,
    pub s: f32,
    /// tamanho do texto escolhido pelo usuário (acessibilidade), multiplica as fontes
    pub text_scale: f32,
    layers: u32,
    /// gravando: o que seria desenhado vai para cá, e nada é desenhado (a troca de tamanho
    /// liga o que cada tamanho desenha e anda de um para o outro)
    rec: Option<Recorder>,
    /// o dispositivo da placa de vídeo em que esta tela desenha (0: tela em memória)
    domain: u64,
    /// a cor do papel de parede (Aparência → "Cor do papel de parede"): o matiz de cada cor
    /// pintada vira o dela; None: as cores de sempre
    pub wall_color: Option<wallcolor::WallColor>,
    /// com a cor do papel de parede: as cores de alerta do widget (`Kind::alert_hues`, matizes em
    /// graus no OKLab), que ficam como são
    pub alert_hues: Option<(f32, f32)>,
    /// o tema claro (vidro claro): cada cor pintada vira a versão dela para o vidro claro
    /// (`lighttheme::light_variant`)
    pub light: bool,
}

/// Pixels BGRA com alfa pré-multiplicado, a 96 dpi (as coordenadas da tela já estão em pixels).
fn bitmap_props() -> D2D1_BITMAP_PROPERTIES {
    D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
    }
}

/// Quanto as imagens guardadas na placa de vídeo (`Canvas::image_kept`) podem ocupar lá, no
/// máximo: o vidro de cada cartão aberto (perto de 1 MB cada) e as animações quadro a quadro (os
/// 60 quadros do equalizador da música), com folga. As usadas há mais tempo saem primeiro.
const GPU_BUDGET: usize = 48 << 20;

/// Uma imagem já enviada para a placa de vídeo.
struct GpuBitmap {
    /// o identificador da `Kept`
    id: u64,
    /// o dispositivo em que ela está (ver `Canvas::on_target`)
    domain: u64,
    bitmap: ID2D1Bitmap,
    bytes: usize,
}

thread_local! {
    /// imagens já enviadas para a placa de vídeo, da usada há mais tempo à mais recente
    static GPU_BITMAPS: RefCell<Vec<GpuBitmap>> = const { RefCell::new(Vec::new()) };
}

/// Um identificador novo para uma `Kept` (nunca se repete enquanto o app está aberto).
fn new_image_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Uma imagem pronta que não muda mais e é desenhada em muitos quadros (o vidro de um cartão, o
/// fundo da capa da música): copiar é barato (é a mesma imagem) e, na placa de vídeo, ela é
/// enviada uma vez só e fica guardada lá (`Canvas::image_kept`) até a última cópia sumir.
#[derive(Clone)]
pub struct Kept(std::rc::Rc<KeptImage>);

struct KeptImage {
    img: Image,
    id: u64,
}

impl Kept {
    /// Guarda `img` (a partir daqui, ela não muda mais).
    pub fn new(img: Image) -> Kept {
        Kept(std::rc::Rc::new(KeptImage { img, id: new_image_id() }))
    }

    /// O identificador da imagem (o mesmo em todas as cópias).
    pub fn id(&self) -> u64 {
        self.0.id
    }
}

impl std::ops::Deref for Kept {
    type Target = Image;
    fn deref(&self) -> &Image {
        &self.0.img
    }
}

impl Drop for KeptImage {
    fn drop(&mut self) {
        // ninguém mais desenha esta imagem: solta a cópia da placa de vídeo
        let id = self.id;
        let _ = GPU_BITMAPS.try_with(|kept| kept.borrow_mut().retain(|entry| entry.id != id));
    }
}

impl Canvas {
    /// Canvas de `w` × `h` pixels, transparente.
    pub fn new(w: u32, h: u32, s: f32) -> Canvas {
        let (w, h) = (w.max(1), h.max(1));
        with(|gfx| unsafe {
            let bmp = gfx
                .wic
                .CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnDemand)
                .expect("CreateBitmap");
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = gfx.d2d.CreateWicBitmapRenderTarget(&bmp, &props).expect("CreateWicBitmapRenderTarget");
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            Canvas { rt, bmp: Some(bmp), w, h, s, text_scale: 1.0, layers: 0, rec: None, domain: 0, wall_color: None, alert_hues: None, light: false }
        })
    }

    /// Tela desenhando direto em `rt` (a superfície da placa de vídeo de uma janela, veja `gpu`),
    /// transparente. Termina com `end`, que não lê os pixels de volta.
    ///
    /// `domain` identifica o dispositivo da placa de vídeo (muda quando ele é refeito): as imagens
    /// guardadas nela (`image_kept`) só servem no mesmo.
    pub fn on_target(rt: ID2D1RenderTarget, w: u32, h: u32, s: f32, domain: u64) -> Canvas {
        unsafe {
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        }
        Canvas { rt, bmp: None, w, h, s, text_scale: 1.0, layers: 0, rec: None, domain, wall_color: None, alert_hues: None, light: false }
    }

    /// Termina o desenho numa tela da placa de vídeo (`on_target`).
    pub fn end(mut self) -> windows::core::Result<()> {
        while self.layers > 0 {
            self.pop_clip();
        }
        unsafe { self.rt.EndDraw(None, None) }
    }

    /// A cor como o Direct2D a recebe: no matiz do papel de parede e na versão do tema claro,
    /// conforme o que a tela usa.
    fn color(&self, rgba: Rgba) -> D2D1_COLOR_F {
        let mut color = self.wall_color.map_or(rgba, |wall| wall.apply_except(rgba, self.alert_hues));
        if self.light {
            color = lighttheme::light_variant(color);
        }
        d2d_color(color)
    }

    /// Desenha `draw` com as cores de sempre, mesmo com a cor do papel de parede ou o tema claro
    /// ligados (o Clawd não muda de cor).
    pub fn own_colors<T>(&mut self, draw: impl FnOnce(&mut Canvas) -> T) -> T {
        let saved = (self.wall_color.take(), std::mem::replace(&mut self.light, false));
        let result = draw(self);
        (self.wall_color, self.light) = saved;
        result
    }

    /// Um pincel de uma cor.
    fn brush(&self, color: Rgba) -> ID2D1SolidColorBrush {
        unsafe { self.rt.CreateSolidColorBrush(&self.color(color), None).expect("brush") }
    }

    /// Um pincel de uma cor ou de um degradê vertical.
    fn brush_of(&self, fill: Fill) -> ID2D1Brush {
        match fill {
            Fill::Solid(color) => self.brush(color).cast().unwrap(),
            Fill::VGrad(y0, y1, top, bottom) => unsafe {
                let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: self.color(top) }, D2D1_GRADIENT_STOP { position: 1.0, color: self.color(bottom) }];
                let coll = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).expect("stops");
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v2(0.0, y0 * self.s), endPoint: v2(0.0, y1 * self.s) };
                self.rt.CreateLinearGradientBrush(&props, None, &coll).expect("gradient").cast().unwrap()
            },
        }
    }

    /// Retângulo arredondado pintado com `fill`.
    pub fn fill_round_rect_with(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, fill: Fill) {
        if self.recording(|| Op::RRect { x0, y0, x1, y1, r, fill }) {
            return;
        }
        let geom = self.round_geom(x0, y0, x1, y1, r);
        unsafe { self.rt.FillGeometry(&geom, &self.brush_of(fill), None) }
    }

    /// O contorno de um retângulo arredondado (cantos contínuos), em unidades lógicas.
    fn round_geom(&self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> ID2D1Geometry {
        let rect = self.rect_px(x0, y0, x1, y1);
        with(|gfx| round_rect_geometry(gfx, rect, r * self.s))
    }

    /// Círculo pintado com `fill`.
    pub fn fill_circle_with(&mut self, cx: f32, cy: f32, r: f32, fill: Fill) {
        if self.recording(|| Op::Circle { cx, cy, r, fill }) {
            return;
        }
        let s = self.s;
        let ellipse = D2D1_ELLIPSE { point: v2(cx * s, cy * s), radiusX: r * s, radiusY: r * s };
        unsafe { self.rt.FillEllipse(&ellipse, &self.brush_of(fill)) }
    }

    /// Lua crescente: o círculo (cx, cy, r) sem o círculo (cx2, cy2, r2).
    pub fn crescent(&mut self, cx: f32, cy: f32, r: f32, cx2: f32, cy2: f32, r2: f32, fill: Fill) {
        if self.recording(|| Op::Crescent { cx, cy, r, cx2, cy2, r2, fill }) {
            return;
        }
        let s = self.s;
        with(|gfx| unsafe {
            let whole = gfx.d2d.CreateEllipseGeometry(&D2D1_ELLIPSE { point: v2(cx * s, cy * s), radiusX: r * s, radiusY: r * s }).expect("ellipse");
            let bite = gfx.d2d.CreateEllipseGeometry(&D2D1_ELLIPSE { point: v2(cx2 * s, cy2 * s), radiusX: r2 * s, radiusY: r2 * s }).expect("ellipse");
            let path = gfx.d2d.CreatePathGeometry().expect("path");
            let sink = path.Open().expect("sink");
            let _ = whole.CombineWithGeometry(&bite, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sink);
            let _ = sink.Close();
            self.rt.FillGeometry(&path, &self.brush_of(fill), None);
        })
    }

    /// Polígono pintado com `fill`.
    pub fn polygon_with(&mut self, pts: &[(f32, f32)], fill: Fill) {
        if self.recording(|| Op::Path { pts: pts.to_vec(), fill, width: None, closed: true }) {
            return;
        }
        if pts.len() < 3 {
            return;
        }
        let s = self.s;
        with(|gfx| unsafe {
            let path = gfx.d2d.CreatePathGeometry().expect("path");
            let sink = path.Open().expect("sink");
            sink.BeginFigure(v2(pts[0].0 * s, pts[0].1 * s), D2D1_FIGURE_BEGIN_FILLED);
            for point in &pts[1..] {
                sink.AddLine(v2(point.0 * s, point.1 * s));
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.rt.FillGeometry(&path, &self.brush_of(fill), None);
        })
    }

    /// Uma forma de vários contornos fechados pintada com `fill`, pela regra par-ímpar: um contorno
    /// dentro de outro vira um furo (as teclas do teclado, a roda do mouse), como nos ícones
    /// preenchidos do macOS (`vector::glyph`).
    pub fn fill_shape(&mut self, parts: &[Vec<(f32, f32)>], fill: Fill) {
        if self.recording(|| Op::Shape { parts: parts.to_vec(), fill }) {
            return;
        }
        if parts.iter().all(|part| part.len() < 3) {
            return;
        }
        let s = self.s;
        with(|gfx| unsafe {
            let path = gfx.d2d.CreatePathGeometry().expect("path");
            let sink = path.Open().expect("sink");
            sink.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
            for part in parts.iter().filter(|part| part.len() >= 3) {
                sink.BeginFigure(v2(part[0].0 * s, part[0].1 * s), D2D1_FIGURE_BEGIN_FILLED);
                for point in &part[1..] {
                    sink.AddLine(v2(point.0 * s, point.1 * s));
                }
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
            let _ = sink.Close();
            self.rt.FillGeometry(&path, &self.brush_of(fill), None);
        })
    }

    /// Linha com pontas redondas pintada com `fill`; `closed` fecha o contorno.
    pub fn line_with(&mut self, pts: &[(f32, f32)], fill: Fill, width: f32, closed: bool) {
        if self.recording(|| Op::Path { pts: pts.to_vec(), fill, width: Some(width), closed }) {
            return;
        }
        if pts.len() < 2 {
            return;
        }
        let s = self.s;
        with(|gfx| unsafe {
            let path = gfx.d2d.CreatePathGeometry().expect("path");
            let sink = path.Open().expect("sink");
            sink.BeginFigure(v2(pts[0].0 * s, pts[0].1 * s), D2D1_FIGURE_BEGIN_HOLLOW);
            for point in &pts[1..] {
                sink.AddLine(v2(point.0 * s, point.1 * s));
            }
            sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            let _ = sink.Close();
            self.rt.DrawGeometry(&path, &self.brush_of(fill), width * s, &gfx.round);
        })
    }

    /// O retângulo em pixels.
    fn rect_px(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> D2D_RECT_F {
        let s = self.s;
        D2D_RECT_F { left: x0 * s, top: y0 * s, right: x1 * s, bottom: y1 * s }
    }

    /// Retângulo arredondado de uma cor.
    pub fn fill_round_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, color: Rgba) {
        if self.recording(|| Op::RRect { x0, y0, x1, y1, r, fill: Fill::Solid(color) }) {
            return;
        }
        let geom = self.round_geom(x0, y0, x1, y1, r);
        unsafe { self.rt.FillGeometry(&geom, &self.brush(color), None) }
    }

    /// O contorno de um retângulo arredondado, todo por dentro dele.
    pub fn stroke_round_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, color: Rgba, width: f32) {
        if self.recording(|| Op::StrokeRRect { x0, y0, x1, y1, r, color, width }) {
            return;
        }
        // o traço fica centrado na borda: recua meia espessura para ficar todo por dentro
        let hw = width / 2.0;
        let geom = self.round_geom(x0 + hw, y0 + hw, x1 - hw, y1 - hw, (r - hw).max(0.0));
        unsafe { self.rt.DrawGeometry(&geom, &self.brush(color), width * self.s, None) }
    }

    /// Círculo de uma cor.
    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, color: Rgba) {
        if self.recording(|| Op::Circle { cx, cy, r, fill: Fill::Solid(color) }) {
            return;
        }
        let s = self.s;
        let ellipse = D2D1_ELLIPSE { point: v2(cx * s, cy * s), radiusX: r * s, radiusY: r * s };
        unsafe { self.rt.FillEllipse(&ellipse, &self.brush(color)) }
    }

    /// O contorno de um círculo (centrado na borda).
    pub fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, color: Rgba, width: f32) {
        if self.recording(|| Op::StrokeCircle { cx, cy, r, color, width }) {
            return;
        }
        let s = self.s;
        let ellipse = D2D1_ELLIPSE { point: v2(cx * s, cy * s), radiusX: r * s, radiusY: r * s };
        unsafe { self.rt.DrawEllipse(&ellipse, &self.brush(color), width * s, None) }
    }

    /// Linha (ou poligonal) com pontas e junções arredondadas.
    pub fn line(&mut self, pts: &[(f32, f32)], color: Rgba, width: f32) {
        if self.recording(|| Op::Path { pts: pts.to_vec(), fill: Fill::Solid(color), width: Some(width), closed: false }) {
            return;
        }
        if pts.len() < 2 {
            return;
        }
        let s = self.s;
        with(|gfx| unsafe {
            let path = gfx.d2d.CreatePathGeometry().expect("path");
            let sink = path.Open().expect("sink");
            sink.BeginFigure(v2(pts[0].0 * s, pts[0].1 * s), D2D1_FIGURE_BEGIN_HOLLOW);
            for point in &pts[1..] {
                sink.AddLine(v2(point.0 * s, point.1 * s));
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
            self.rt.DrawGeometry(&path, &self.brush(color), width * s, &gfx.round);
        })
    }

    /// Polígono preenchido.
    pub fn polygon(&mut self, pts: &[(f32, f32)], color: Rgba) {
        if self.recording(|| Op::Path { pts: pts.to_vec(), fill: Fill::Solid(color), width: None, closed: true }) {
            return;
        }
        if pts.len() < 3 {
            return;
        }
        let s = self.s;
        with(|gfx| unsafe {
            let path = gfx.d2d.CreatePathGeometry().expect("path");
            let sink = path.Open().expect("sink");
            sink.BeginFigure(v2(pts[0].0 * s, pts[0].1 * s), D2D1_FIGURE_BEGIN_FILLED);
            for point in &pts[1..] {
                sink.AddLine(v2(point.0 * s, point.1 * s));
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.rt.FillGeometry(&path, &self.brush(color), None);
        })
    }

    /// Arco de círculo de `start` a `end` graus (0 = 3 horas, sentido horário), com pontas redondas.
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, start: f32, end: f32, color: Rgba, width: f32) {
        if self.recording(|| Op::Arc { cx, cy, r, start, end, color, width }) {
            return;
        }
        let sweep = end - start;
        if sweep.abs() < 0.01 {
            return;
        }
        let s = self.s;
        let pt = |deg: f32| {
            let angle = deg.to_radians();
            v2((cx + r * angle.cos()) * s, (cy + r * angle.sin()) * s)
        };
        with(|gfx| unsafe {
            let path = gfx.d2d.CreatePathGeometry().expect("path");
            let sink = path.Open().expect("sink");
            sink.BeginFigure(pt(start), D2D1_FIGURE_BEGIN_HOLLOW);
            // arcos de no máximo 180°, para o Direct2D não se confundir com o sentido
            let steps = (sweep.abs() / 179.0).ceil() as i32;
            for i in 1..=steps {
                let to = start + sweep * i as f32 / steps as f32;
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: pt(to),
                    size: D2D_SIZE_F { width: r * s, height: r * s },
                    rotationAngle: 0.0,
                    sweepDirection: if sweep > 0.0 { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
            self.rt.DrawGeometry(&path, &self.brush(color), width * s, &gfx.round);
        })
    }

    /// Retângulo (arredondado) com degradê vertical de `top` a `bottom`, entre as alturas y0 e y1.
    pub fn gradient_round_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, stops: &[(f32, Rgba)], gy0: f32, gy1: f32) {
        if self.recording(|| Op::GradV { x0, y0, x1, y1, r, stops: stops.to_vec(), g0: gy0, g1: gy1 }) {
            return;
        }
        let s = self.s;
        unsafe {
            let stops: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(position, stop)| D2D1_GRADIENT_STOP { position, color: self.color(stop) }).collect();
            let coll = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).expect("stops");
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v2(0.0, gy0 * s), endPoint: v2(0.0, gy1 * s) };
            let brush = self.rt.CreateLinearGradientBrush(&props, None, &coll).expect("gradient");
            self.rt.FillGeometry(&self.round_geom(x0, y0, x1, y1, r), &brush, None);
        }
    }

    /// Retângulo (arredondado) com degradê horizontal; as posições das cores vão de gx0 a gx1.
    pub fn gradient_h(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, stops: &[(f32, Rgba)], gx0: f32, gx1: f32) {
        if self.recording(|| Op::GradH { x0, y0, x1, y1, r, stops: stops.to_vec(), g0: gx0, g1: gx1 }) {
            return;
        }
        let s = self.s;
        unsafe {
            let stops: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(position, stop)| D2D1_GRADIENT_STOP { position, color: self.color(stop) }).collect();
            let coll = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).expect("stops");
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v2(gx0 * s, 0.0), endPoint: v2(gx1 * s, 0.0) };
            let brush = self.rt.CreateLinearGradientBrush(&props, None, &coll).expect("gradient");
            self.rt.FillGeometry(&self.round_geom(x0, y0, x1, y1, r), &brush, None);
        }
    }

    /// Contorno arredondado (todo por dentro do retângulo) e, por dentro dele, um véu bem leve,
    /// os dois com uma luz redonda em (cx, cy): `color` no centro, sumindo até `radius`. É o
    /// reflexo do mouse na borda do vidro; um traço só, liso (sem as emendas de traços curtos).
    #[allow(clippy::too_many_arguments)]
    pub fn glow_round_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, cx: f32, cy: f32, radius: f32, color: Rgba, width: f32, veil: f32) {
        if self.recording(|| Op::Glow { x0, y0, x1, y1, r, cx, cy, radius, color, width, veil }) {
            return;
        }
        let s = self.s;
        let hw = width / 2.0;
        unsafe {
            let brush = |center: Rgba| {
                let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: self.color(center) }, D2D1_GRADIENT_STOP { position: 1.0, color: self.color(center.with_a(0)) }];
                let coll = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).expect("stops");
                let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: v2(cx * s, cy * s), gradientOriginOffset: v2(0.0, 0.0), radiusX: radius * s, radiusY: radius * s };
                self.rt.CreateRadialGradientBrush(&props, None, &coll).expect("radial")
            };
            if veil > 0.0 {
                self.rt.FillGeometry(&self.round_geom(x0, y0, x1, y1, r), &brush(color.with_a((color.3 as f32 * veil) as u8)), None);
            }
            let geom = self.round_geom(x0 + hw, y0 + hw, x1 - hw, y1 - hw, (r - hw).max(0.0));
            self.rt.DrawGeometry(&geom, &brush(color), width * s, None);
        }
    }

    /// Elipse (cx, cy, rx, ry) com degradê radial do centro para fora: `stops` de 0 (centro) a 1
    /// (borda). Luzes suaves: o sol no céu, faixas de neblina, flocos macios.
    pub fn fill_radial(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, stops: &[(f32, Rgba)]) {
        if self.recording(|| Op::Radial { cx, cy, rx, ry, stops: stops.to_vec() }) {
            return;
        }
        if rx <= 0.0 || ry <= 0.0 {
            return;
        }
        let s = self.s;
        unsafe {
            let stops: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(position, stop)| D2D1_GRADIENT_STOP { position, color: self.color(stop) }).collect();
            let coll = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).expect("stops");
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: v2(cx * s, cy * s), gradientOriginOffset: v2(0.0, 0.0), radiusX: rx * s, radiusY: ry * s };
            let brush = self.rt.CreateRadialGradientBrush(&props, None, &coll).expect("radial");
            let ellipse = D2D1_ELLIPSE { point: v2(cx * s, cy * s), radiusX: rx * s, radiusY: ry * s };
            self.rt.FillEllipse(&ellipse, &brush);
        }
    }

    /// Muitos traços retos (x0, y0, x1, y1) da mesma cor e espessura, de uma vez só (a chuva:
    /// centenas de gotas por quadro custariam um desenho cada).
    pub fn segments(&mut self, segs: &[(f32, f32, f32, f32)], color: Rgba, width: f32) {
        if self.recording(|| Op::Segments { segs: segs.to_vec(), color, width }) {
            return;
        }
        if segs.is_empty() {
            return;
        }
        let s = self.s;
        with(|gfx| unsafe {
            let path = gfx.d2d.CreatePathGeometry().expect("path");
            let sink = path.Open().expect("sink");
            for &(x0, y0, x1, y1) in segs {
                sink.BeginFigure(v2(x0 * s, y0 * s), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddLine(v2(x1 * s, y1 * s));
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            let _ = sink.Close();
            self.rt.DrawGeometry(&path, &self.brush(color), width * s, &gfx.round);
        })
    }

    /// Contorno arredondado com degradê vertical (a borda clara do vidro).
    pub fn gradient_stroke_round_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, top: Rgba, bottom: Rgba, width: f32) {
        if self.recording(|| Op::StrokeV { x0, y0, x1, y1, r, top, bottom, width }) {
            return;
        }
        let s = self.s;
        let hw = width / 2.0;
        unsafe {
            let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: self.color(top) }, D2D1_GRADIENT_STOP { position: 1.0, color: self.color(bottom) }];
            let coll = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).expect("stops");
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v2(0.0, y0 * s), endPoint: v2(0.0, y1 * s) };
            let brush = self.rt.CreateLinearGradientBrush(&props, None, &coll).expect("gradient");
            let geom = self.round_geom(x0 + hw, y0 + hw, x1 - hw, y1 - hw, (r - hw).max(0.0));
            self.rt.DrawGeometry(&geom, &brush, width * s, None);
        }
    }

    /// Linha horizontal fina, alinhada ao pixel (divisórias): espessura de 1 pixel lógico.
    pub fn hline_px(&mut self, x0: f32, x1: f32, y: f32, color: Rgba) {
        if self.recording(|| Op::HLine { x0, x1, y, color }) {
            return;
        }
        let thickness = self.s.round().max(1.0);
        let py = (y * self.s).round();
        let rect = D2D_RECT_F { left: x0 * self.s, top: py, right: x1 * self.s, bottom: py + thickness };
        unsafe { self.rt.FillRectangle(&rect, &self.brush(color)) }
    }

    /// Linha vertical fina, alinhada ao pixel.
    pub fn vline_px(&mut self, x: f32, y0: f32, y1: f32, color: Rgba) {
        if self.recording(|| Op::VLine { x, y0, y1, color }) {
            return;
        }
        let thickness = self.s.round().max(1.0);
        let px = (x * self.s).round();
        let rect = D2D_RECT_F { left: px, top: y0 * self.s, right: px + thickness, bottom: y1 * self.s };
        unsafe { self.rt.FillRectangle(&rect, &self.brush(color)) }
    }

    /// Recorte retangular (área rolável): até `pop_rect_clip`, só aparece o que estiver dentro.
    pub fn push_rect_clip(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        if let Some(recorder) = self.rec.as_mut() {
            recorder.layers.push(Layer::Rect(x0, y0, x1, y1));
            return;
        }
        let rect = self.rect_px(x0, y0, x1, y1);
        unsafe { self.rt.PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_ALIASED) }
    }

    /// Fecha o último `push_rect_clip`.
    pub fn pop_rect_clip(&mut self) {
        if let Some(recorder) = self.rec.as_mut() {
            if let Some(i) = recorder.layers.iter().rposition(|layer| matches!(layer, Layer::Rect(..))) {
                recorder.layers.remove(i);
            }
            return;
        }
        unsafe { self.rt.PopAxisAlignedClip() }
    }

    /// Daqui até `reset_transform`, tudo sai `factor` vezes maior (ou menor), em volta de (cx, cy).
    pub fn scale_about(&mut self, cx: f32, cy: f32, factor: f32) {
        let (px, py) = (cx * self.s, cy * self.s);
        let matrix = windows_numerics::Matrix3x2 { M11: factor, M12: 0.0, M21: 0.0, M22: factor, M31: px * (1.0 - factor), M32: py * (1.0 - factor) };
        unsafe { self.rt.SetTransform(&matrix) }
    }

    /// Volta ao desenho sem escala (depois de `scale_about`).
    pub fn reset_transform(&mut self) {
        unsafe { self.rt.SetTransform(&windows_numerics::Matrix3x2::identity()) }
    }

    /// Daqui até `pop_clip`, só aparece o que estiver dentro do retângulo arredondado.
    pub fn push_round_clip(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) {
        if let Some(recorder) = self.rec.as_mut() {
            recorder.layers.push(Layer::Clip(Clip { x0, y0, x1, y1, radius: r }));
            return;
        }
        let geom = self.round_geom(x0, y0, x1, y1, r);
        // a camada só precisa cobrir o recorte (com folga para a borda suavizada): com limites
        // enormes, a placa de vídeo preparava uma camada do tamanho da tela inteira
        let pad = 2.0;
        let mut bounds = self.rect_px(x0, y0, x1, y1);
        (bounds.left, bounds.top, bounds.right, bounds.bottom) = (bounds.left - pad, bounds.top - pad, bounds.right + pad, bounds.bottom + pad);
        self.push_layer(bounds, Some(geom.cast().unwrap()), 1.0);
    }

    /// Começa uma camada (até `pop_clip`) sem criar um objeto de camada a cada vez: o Direct2D
    /// reaproveita as dele.
    fn push_layer(&mut self, bounds: D2D_RECT_F, mask: Option<ID2D1Geometry>, opacity: f32) {
        unsafe {
            let params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: bounds,
                geometricMask: std::mem::ManuallyDrop::new(mask),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: windows_numerics::Matrix3x2::identity(),
                opacity,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            match self.rt.cast::<ID2D1DeviceContext>() {
                Ok(dc) => dc.PushLayer(&params, None),
                Err(_) => {
                    // (sem o contexto do Direct2D 1.1: com um objeto de camada, como antes)
                    let old = D2D1_LAYER_PARAMETERS {
                        contentBounds: params.contentBounds,
                        geometricMask: std::mem::ManuallyDrop::new((*params.geometricMask).clone()),
                        maskAntialiasMode: params.maskAntialiasMode,
                        maskTransform: params.maskTransform,
                        opacity,
                        opacityBrush: std::mem::ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS_NONE,
                    };
                    let layer = self.rt.CreateLayer(None).expect("layer");
                    self.rt.PushLayer(&old, &layer);
                    let _ = std::mem::ManuallyDrop::into_inner(old.geometricMask);
                }
            }
            // devolve a referência guardada no ManuallyDrop
            let _ = std::mem::ManuallyDrop::into_inner(params.geometricMask);
        }
        self.layers += 1;
    }

    /// Daqui até `pop_clip`, tudo é desenhado com a opacidade `alpha` (0 a 1), como uma camada só.
    pub fn push_opacity(&mut self, alpha: f32) {
        if let Some(recorder) = self.rec.as_mut() {
            recorder.layers.push(Layer::Alpha(alpha.clamp(0.0, 1.0)));
            return;
        }
        self.push_layer(D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 }, None, alpha.clamp(0.0, 1.0));
    }

    /// Fecha o último `push_round_clip` ou `push_opacity`.
    pub fn pop_clip(&mut self) {
        if let Some(recorder) = self.rec.as_mut() {
            if let Some(i) = recorder.layers.iter().rposition(|layer| !matches!(layer, Layer::Rect(..))) {
                recorder.layers.remove(i);
            }
            return;
        }
        if self.layers > 0 {
            unsafe { self.rt.PopLayer() };
            self.layers -= 1;
        }
    }

    /// Cola uma imagem (pixels) com o canto em (x, y) lógicos, no tamanho dela.
    pub fn image(&mut self, img: &Image, x: f32, y: f32) {
        let (px, py) = ((x * self.s).round(), (y * self.s).round());
        let s = self.s;
        if self.recording(|| Op::Image { img: img.clone(), x: px / s, y: py / s, w: img.w as f32 / s, h: img.h as f32 / s, opacity: 1.0, sharp: false }) {
            return;
        }
        self.image_px(img, px, py, img.w as f32, img.h as f32, 1.0);
    }

    /// Como `image`, para uma imagem guardada (`Kept`): na placa de vídeo, ela é enviada uma vez
    /// só; na tela em memória, é igual a `image`. O desenho é o mesmo.
    pub fn image_kept(&mut self, img: &Kept, x: f32, y: f32) {
        let (px, py) = ((x * self.s).round(), (y * self.s).round());
        if self.domain == 0 || self.rec.is_some() {
            self.image(img, x, y);
            return;
        }
        self.image_px_kept(img, px, py, img.w as f32, img.h as f32, 1.0);
    }

    /// Como `image_px`, para uma imagem guardada (`Kept`).
    pub fn image_px_kept(&mut self, img: &Kept, x: f32, y: f32, w: f32, h: f32, opacity: f32) {
        if self.domain == 0 || self.rec.is_some() {
            self.image_px(img, x, y, w, h, opacity);
            return;
        }
        if img.w == 0 || img.h == 0 {
            return;
        }
        let (domain, id) = (self.domain, img.id());
        let bmp = GPU_BITMAPS.with(|kept| {
            let mut kept = kept.borrow_mut();
            if let Some(i) = kept.iter().position(|entry| entry.id == id && entry.domain == domain) {
                // usada agora: vai para o fim (a última a sair)
                let entry = kept.remove(i);
                let bmp = entry.bitmap.clone();
                kept.push(entry);
                return Some(bmp);
            }
            let bmp = crate::gfx::meter::time("keyed", crate::gfx::meter::Step::Upload, || unsafe { self.rt.CreateBitmap(D2D_SIZE_U { width: img.w, height: img.h }, Some(img.px.as_ptr() as _), img.w * 4, &bitmap_props()) }).ok()?;
            // as de outro dispositivo não servem mais (ele foi refeito)
            kept.retain(|entry| entry.domain == domain);
            let bytes = (img.w * img.h * 4) as usize;
            let mut total: usize = kept.iter().map(|entry| entry.bytes).sum();
            while !kept.is_empty() && total + bytes > GPU_BUDGET {
                total -= kept.remove(0).bytes;
            }
            kept.push(GpuBitmap { id, domain, bitmap: bmp.clone(), bytes });
            Some(bmp)
        });
        let Some(bmp) = bmp else { return self.image_px(img, x, y, w, h, opacity) };
        let dest = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h };
        unsafe { self.rt.DrawBitmap(&bmp, Some(&dest), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) };
    }

    /// Cola uma imagem no retângulo w×h com o canto em (x, y) (em pontos), nítida: ela é
    /// redimensionada antes, com um filtro de qualidade, para o tamanho exato em pixels, e cai
    /// pixel a pixel. Esticar na hora (`image_px`) usa interpolação bilinear, que serrilha as
    /// bordas quando reduz muito (um ícone de 64 px desenhado com 33).
    pub fn image_sharp(&mut self, img: &Image, x: f32, y: f32, w: f32, h: f32, opacity: f32) {
        if self.recording(|| Op::Image { img: img.clone(), x, y, w, h, opacity, sharp: true }) {
            return;
        }
        let s = self.s;
        let (px, py) = ((x * s).round(), (y * s).round());
        let (pw, ph) = (((x + w) * s).round() - px, ((y + h) * s).round() - py);
        if pw < 1.0 || ph < 1.0 {
            return;
        }
        if (pw as u32, ph as u32) == (img.w, img.h) {
            self.image_px(img, px, py, pw, ph, opacity);
        } else {
            let fitted = resize_photo(img, pw as u32, ph as u32);
            self.image_px(&fitted, px, py, pw, ph, opacity);
        }
    }

    /// Cola uma imagem num retângulo em pixels (esticando, com suavização).
    pub fn image_px(&mut self, img: &Image, x: f32, y: f32, w: f32, h: f32, opacity: f32) {
        let s = self.s;
        if self.recording(|| Op::Image { img: img.clone(), x: x / s, y: y / s, w: w / s, h: h / s, opacity, sharp: false }) {
            return;
        }
        if img.w == 0 || img.h == 0 {
            return;
        }
        unsafe {
            let target = if self.domain != 0 { "gpu" } else { "memória" };
            let bmp = crate::gfx::meter::time(target, crate::gfx::meter::Step::Upload, || {
                self.rt.CreateBitmap(D2D_SIZE_U { width: img.w, height: img.h }, Some(img.px.as_ptr() as _), img.w * 4, &bitmap_props())
            })
            .expect("bitmap");
            let dest = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h };
            self.rt.DrawBitmap(&bmp, Some(&dest), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
    }

    /// O tamanho da fonte em pixels (com o tamanho do texto escolhido; os ícones não mudam).
    fn font_px(&self, size: f32, face: Face) -> f32 {
        if face == Face::Icons {
            size * self.s
        } else {
            (size * self.s * self.text_scale).round()
        }
    }

    /// Largura de um texto, em unidades lógicas.
    pub fn text_width(&self, text: &str, face: Face, size: f32) -> f32 {
        let px = self.font_px(size, face);
        with(|gfx| gfx.measure(text, face, px).width) / self.s
    }

    /// Distância do topo da fonte (onde fica o `y` das âncoras `*A`) até a linha de base, em
    /// unidades lógicas.
    pub fn baseline(&self, face: Face, size: f32) -> f32 {
        let px = self.font_px(size, face);
        with(|gfx| gfx.measure("0", face, px).baseline) / self.s
    }

    /// Quebra o texto em até `max_lines` linhas de largura `max_w`; a última leva o resto
    /// (e é cortada com "…" ao escrever).
    pub fn wrap(&self, text: &str, face: Face, size: f32, max_w: f32, max_lines: usize) -> Vec<String> {
        // o espaço que não quebra (\u{a0}) mantém as palavras juntas ("12 h")
        let words: Vec<&str> = text.split(|ch: char| ch.is_whitespace() && ch != '\u{a0}').filter(|word| !word.is_empty()).collect();
        // numa linha só, vai tudo nela (quem escreve corta com "…" o que passar)
        if max_lines <= 1 {
            return if words.is_empty() { Vec::new() } else { vec![words.join(" ")] };
        }
        let mut lines = Vec::new();
        let mut current = String::new();
        let mut i = 0;
        while i < words.len() {
            let trial = if current.is_empty() { words[i].to_string() } else { format!("{current} {}", words[i]) };
            if current.is_empty() || self.text_width(&trial, face, size) <= max_w {
                current = trial;
                i += 1;
                continue;
            }
            lines.push(std::mem::take(&mut current));
            if lines.len() == max_lines - 1 {
                current = words[i..].join(" ");
                break;
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
        lines
    }

    /// Como `wrap`, mas com as linhas de larguras parecidas (o "text-wrap: balance" da web): uma
    /// frase em duas linhas não termina com uma palavra sozinha embaixo ("O DJ saiu pra tomar um
    /// / café" vira "O DJ saiu pra / tomar um café"). Se não couber nem assim, fica como `wrap`.
    pub fn wrap_balanced(&self, text: &str, face: Face, size: f32, max_w: f32, max_lines: usize) -> Vec<String> {
        let lines = self.wrap(text, face, size, max_w, max_lines);
        let fits = |list: &[String], width: f32| list.iter().all(|line| self.text_width(line, face, size) <= width + 0.01);
        if lines.len() < 2 || !fits(&lines, max_w) {
            return lines;
        }
        // a menor largura que ainda dá o mesmo número de linhas, todas cabendo (14 passos de uma
        // busca binária)
        let count = lines.len();
        let (mut lo, mut hi) = (max_w * 0.4, max_w);
        for _ in 0..14 {
            let mid = (lo + hi) / 2.0;
            let trial = self.wrap(text, face, size, mid, max_lines);
            if trial.len() == count && fits(&trial, mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        self.wrap(text, face, size, hi, max_lines)
    }

    /// Escreve um texto; (x, y) é o ponto de `anchor`. Corta com "…" se passar de `max_w`.
    /// Devolve a largura escrita (lógica).
    pub fn text(&mut self, x: f32, y: f32, text: &str, face: Face, size: f32, color: Rgba, anchor: Anchor, max_w: Option<f32>) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let px = self.font_px(size, face);
        let s = self.s;
        if self.rec.is_some() {
            let (text, left, base, width) = with(|gfx| {
                let text = fit_text(gfx, text, face, px, max_w.map(|max| max * s));
                let measured = gfx.measure(&text, face, px);
                let (left, base) = text_origin(x * s, y * s, anchor, &measured);
                (text, left / s, base / s, measured.width / s)
            });
            self.recording(|| Op::Text { left, base, text, face, size, color });
            return width;
        }
        with(|gfx| {
            let text = fit_text(gfx, text, face, px, max_w.map(|max| max * s));
            let measured = gfx.measure(&text, face, px);
            let (left, base) = text_origin(x * s, y * s, anchor, &measured);
            // (a linha de base arredondada para o pixel: texto nítido)
            let top = base.round() - measured.baseline;
            unsafe {
                self.rt.DrawTextLayout(v2(left.round(), top), &measured.layout, &self.brush(color), D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            measured.width / s
        })
    }

    /// Um texto já posicionado: o canto esquerdo e a linha de base (de uma gravação).
    fn text_at(&mut self, left: f32, base: f32, text: &str, face: Face, size: f32, color: Rgba) {
        if text.is_empty() || size <= 0.5 {
            return;
        }
        let px = self.font_px(size, face);
        let s = self.s;
        with(|gfx| {
            let measured = gfx.measure(text, face, px);
            let top = (base * s).round() - measured.baseline;
            unsafe {
                self.rt.DrawTextLayout(v2((left * s).round(), top), &measured.layout, &self.brush(color), D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        })
    }

    /// Uma tela que só grava: os desenhos viram uma lista (com o recorte e a opacidade de cada
    /// um), sem pintar nada. As medidas de texto funcionam como numa tela comum.
    pub fn recorder(s: f32, text_scale: f32) -> Canvas {
        let mut c = Canvas::new(1, 1, s);
        c.text_scale = text_scale;
        c.rec = Some(Recorder::default());
        c
    }

    /// O que foi gravado.
    pub fn take_recording(mut self) -> Vec<Rec> {
        let ops = self.rec.take().map(|recorder| recorder.ops).unwrap_or_default();
        let _ = self.finish();
        ops
    }

    /// Grava `op` se esta tela está gravando (e aí não desenha nada).
    fn recording(&mut self, op: impl FnOnce() -> Op) -> bool {
        match self.rec.as_mut() {
            Some(recorder) => {
                recorder.push(op());
                true
            }
            None => false,
        }
    }

    /// Desenha uma operação gravada.
    pub fn play(&mut self, op: &Op) {
        match op {
            &Op::RRect { x0, y0, x1, y1, r, fill } => self.fill_round_rect_with(x0, y0, x1, y1, r, fill),
            &Op::StrokeRRect { x0, y0, x1, y1, r, color, width } => self.stroke_round_rect(x0, y0, x1, y1, r, color, width),
            Op::GradV { x0, y0, x1, y1, r, stops, g0, g1 } => self.gradient_round_rect(*x0, *y0, *x1, *y1, *r, stops, *g0, *g1),
            Op::GradH { x0, y0, x1, y1, r, stops, g0, g1 } => self.gradient_h(*x0, *y0, *x1, *y1, *r, stops, *g0, *g1),
            &Op::StrokeV { x0, y0, x1, y1, r, top, bottom, width } => self.gradient_stroke_round_rect(x0, y0, x1, y1, r, top, bottom, width),
            &Op::Glow { x0, y0, x1, y1, r, cx, cy, radius, color, width, veil } => self.glow_round_rect(x0, y0, x1, y1, r, cx, cy, radius, color, width, veil),
            &Op::Circle { cx, cy, r, fill } => self.fill_circle_with(cx, cy, r, fill),
            &Op::StrokeCircle { cx, cy, r, color, width } => self.stroke_circle(cx, cy, r, color, width),
            &Op::Crescent { cx, cy, r, cx2, cy2, r2, fill } => self.crescent(cx, cy, r, cx2, cy2, r2, fill),
            Op::Radial { cx, cy, rx, ry, stops } => self.fill_radial(*cx, *cy, *rx, *ry, stops),
            Op::Path { pts, fill, width, closed } => match width {
                Some(width) => self.line_with(pts, *fill, *width, *closed),
                None => self.polygon_with(pts, *fill),
            },
            Op::Shape { parts, fill } => self.fill_shape(parts, *fill),
            &Op::Arc { cx, cy, r, start, end, color, width } => self.arc(cx, cy, r, start, end, color, width),
            Op::Segments { segs, color, width } => self.segments(segs, *color, *width),
            &Op::HLine { x0, x1, y, color } => self.hline_px(x0, x1, y, color),
            &Op::VLine { x, y0, y1, color } => self.vline_px(x, y0, y1, color),
            Op::Image { img, x, y, w, h, opacity, sharp } => {
                if *sharp {
                    self.image_sharp(img, *x, *y, *w, *h, *opacity);
                } else {
                    let s = self.s;
                    self.image_px(img, x * s, y * s, w * s, h * s, *opacity);
                }
            }
            Op::Text { left, base, text, face, size, color } => self.text_at(*left, *base, text, *face, *size, *color),
        }
    }

    /// Termina o desenho e devolve os pixels.
    pub fn finish(mut self) -> Image {
        while self.layers > 0 {
            self.pop_clip();
        }
        unsafe {
            let _ = self.rt.EndDraw(None, None);
            let mut img = Image::new(self.w, self.h);
            let rect = WICRect { X: 0, Y: 0, Width: self.w as i32, Height: self.h as i32 };
            if let Some(bmp) = &self.bmp {
                let _ = bmp.CopyPixels(&rect, self.w * 4, &mut img.px);
            }
            img
        }
    }
}

/// Abre uma imagem do disco (JPG, PNG, BMP...) como BGRA pré-multiplicado.
pub fn load_image(path: &std::path::Path) -> Option<Image> {
    let wpath = wide(&path.to_string_lossy());
    with(|gfx| unsafe {
        let dec = gfx.wic.CreateDecoderFromFilename(PCWSTR(wpath.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let conv = gfx.wic.CreateFormatConverter().ok()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let (mut w, mut h) = (0, 0);
        conv.GetSize(&mut w, &mut h).ok()?;
        let mut img = Image::new(w, h);
        conv.CopyPixels(std::ptr::null(), w * 4, &mut img.px).ok()?;
        Some(img)
    })
}

/// Redimensiona uma imagem com boa qualidade (WIC "Fant").
pub fn resize(img: &Image, w: u32, h: u32) -> Image {
    scale_with(img, w, h, WICBitmapInterpolationModeFant)
}

/// Redimensiona para mostrar uma foto (capas): "Fant" para reduzir e cúbica de alta qualidade
/// para ampliar, que não deixa os pixels quadrados aparecerem.
pub fn resize_photo(img: &Image, w: u32, h: u32) -> Image {
    let mode = if w > img.w || h > img.h { WICBitmapInterpolationModeHighQualityCubic } else { WICBitmapInterpolationModeFant };
    scale_with(img, w, h, mode)
}

/// Redimensiona com o filtro `mode` do WIC.
fn scale_with(img: &Image, w: u32, h: u32, mode: WICBitmapInterpolationMode) -> Image {
    let (w, h) = (w.max(1), h.max(1));
    with(|gfx| unsafe {
        let src = gfx
            .wic
            .CreateBitmapFromMemory(img.w, img.h, &GUID_WICPixelFormat32bppPBGRA, img.w * 4, &img.px)
            .expect("bitmap");
        let scaler = gfx.wic.CreateBitmapScaler().expect("scaler");
        scaler.Initialize(&src, w, h, mode).expect("scale");
        let mut out = Image::new(w, h);
        let _ = scaler.CopyPixels(std::ptr::null(), w * 4, &mut out.px);
        out
    })
}

/// O mesmo objeto COM, como `IUnknown`.
#[allow(dead_code)]
pub fn as_unknown<T: Interface>(object: &T) -> windows::core::IUnknown {
    object.cast().unwrap()
}

/// Salva a imagem como PNG (as capas das músicas guardadas, e nos testes e nas imagens do
/// README).
pub fn save_png(img: &Image, path: &std::path::Path) -> windows::core::Result<()> {
    let wpath = wide(&path.to_string_lossy());
    with(|gfx| unsafe {
        let src = gfx.wic.CreateBitmapFromMemory(img.w, img.h, &GUID_WICPixelFormat32bppPBGRA, img.w * 4, &img.px)?;
        let conv = gfx.wic.CreateFormatConverter()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let stream = gfx.wic.CreateStream()?;
        stream.InitializeFromFilename(PCWSTR(wpath.as_ptr()), windows::Win32::Foundation::GENERIC_WRITE.0)?;
        let enc = gfx.wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.unwrap();
        frame.Initialize(None)?;
        frame.SetSize(img.w, img.h)?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt)?;
        frame.WriteSource(&conv, std::ptr::null())?;
        frame.Commit()?;
        enc.Commit()
    })
}

/// Decodifica uma imagem que está na memória (ex.: a capa do disco vinda do Windows).
pub fn decode_image(bytes: &[u8]) -> Option<Image> {
    with(|gfx| unsafe {
        let stream = gfx.wic.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let dec = gfx.wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let conv = gfx.wic.CreateFormatConverter().ok()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let (mut w, mut h) = (0, 0);
        conv.GetSize(&mut w, &mut h).ok()?;
        let mut img = Image::new(w, h);
        conv.CopyPixels(std::ptr::null(), w * 4, &mut img.px).ok()?;
        Some(img)
    })
}

/// Recorta o meio da imagem num quadrado e redimensiona para `px` (como o ImageOps.fit).
pub fn fit_square(img: &Image, px: u32) -> Image {
    fit_cover(img, px, px)
}

/// Pedaço w×h da imagem a partir de (x, y) (que precisa estar dentro dela).
pub fn crop(img: &Image, x: u32, y: u32, w: u32, h: u32) -> Image {
    let (w, h) = (w.min(img.w - x).max(1), h.min(img.h - y).max(1));
    let mut out = Image::new(w, h);
    for row in 0..h {
        let from = (((row + y) * img.w + x) * 4) as usize;
        let to = (row * w * 4) as usize;
        out.px[to..to + w as usize * 4].copy_from_slice(&img.px[from..from + w as usize * 4]);
    }
    out
}

/// O meio da imagem na proporção w:h (o maior pedaço que cabe), já em w×h pixels: a imagem
/// cobre o retângulo inteiro sem deformar, cortando o mesmo tanto dos dois lados.
pub fn fit_cover(img: &Image, w: u32, h: u32) -> Image {
    let (w, h) = (w.max(1), h.max(1));
    let (sw, sh) = (img.w.max(1) as u64, img.h.max(1) as u64);
    // largura e altura do recorte: a imagem inteira num sentido, a proporção pedida no outro
    let (cw, ch) = if sw * h as u64 > sh * w as u64 {
        (((sh * w as u64 + h as u64 / 2) / h as u64).max(1) as u32, sh as u32)
    } else {
        (sw as u32, ((sw * h as u64 + w as u64 / 2) / w as u64).max(1) as u32)
    };
    let part = crop(img, (img.w - cw.min(img.w)) / 2, (img.h - ch.min(img.h)) / 2, cw, ch);
    resize_photo(&part, w, h)
}

/// Tira as faixas pretas em volta da imagem (vídeos 16:9 dentro de uma miniatura 4:3, por
/// exemplo). Uma faixa é uma linha (ou coluna) quase toda escura; tira no máximo 1/4 de cada lado.
///
/// As faixas de verdade ficam centralizadas e acabam antes de 1/4: tira o mesmo tanto dos dois
/// lados (o menor dos dois, porque uma cena escura pode encostar numa das faixas), e nada se o
/// escuro passa de 1/4 dos dois lados (é a própria imagem, como a capa preta do "AM"). Imagem
/// quadrada não é miniatura de vídeo (é capa de música): fica como está.
pub fn trim_bars(img: &Image) -> Image {
    if img.w.abs_diff(img.h) * 50 <= img.w.max(img.h) {
        return img.clone();
    }
    let dark = |x: u32, y: u32| {
        let i = ((y * img.w + x) * 4) as usize;
        img.px[i].max(img.px[i + 1]).max(img.px[i + 2]) < 24
    };
    let row_dark = |y: u32| (0..img.w).filter(|&x| dark(x, y)).count() as u32 * 20 >= img.w * 19;
    let col_dark = |x: u32, y0: u32, y1: u32| (y0..y1).filter(|&y| dark(x, y)).count() as u32 * 20 >= (y1 - y0) * 19;
    // quanto tirar dos dois lados, a partir das faixas escuras de cada um
    let both = |one_side: u32, other_side: u32, limit: u32| if one_side.min(other_side) >= limit { 0 } else { one_side.min(other_side) };
    let (vlimit, hlimit) = (img.h / 4, img.w / 4);
    let (mut top, mut bottom) = (0, 0);
    while top < vlimit && row_dark(top) {
        top += 1;
    }
    while bottom < vlimit && row_dark(img.h - 1 - bottom) {
        bottom += 1;
    }
    let bar = both(top, bottom, vlimit);
    let (y0, y1) = (bar, img.h - bar);
    let (mut left, mut right) = (0, 0);
    while left < hlimit && col_dark(left, y0, y1) {
        left += 1;
    }
    while right < hlimit && col_dark(img.w - 1 - right, y0, y1) {
        right += 1;
    }
    let side = both(left, right, hlimit);
    if (bar, side) == (0, 0) {
        return img.clone();
    }
    crop(img, side, bar, img.w - 2 * side, img.h - 2 * bar)
}

#[cfg(test)]
mod digit_tests {
    use super::*;

    /// Algarismos de largura igual: "11:11" e "00:00" ocupam o mesmo espaço.
    #[test]
    fn tabular_digits() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let c = Canvas::new(1, 1, 1.0);
        for face in [Face::Numbers, Face::Regular, Face::Semibold] {
            let (a, b) = (c.text_width("11:11", face, 40.0), c.text_width("00:00", face, 40.0));
            assert!((a - b).abs() < 0.5, "{face:?}: 11:11 = {a}, 00:00 = {b}");
        }
    }
}

#[cfg(test)]
mod wrap_tests {
    use super::*;

    #[test]
    fn wrap_keeps_the_line_limit() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let c = Canvas::new(1, 1, 1.0);
        let text = "O ponto de orvalho está em dezesseis graus agora";
        assert_eq!(c.wrap(text, Face::Regular, 11.0, 60.0, 1), vec![text.to_string()]);
        assert_eq!(c.wrap(text, Face::Regular, 11.0, 60.0, 2).len(), 2);
        assert!(c.wrap(text, Face::Regular, 11.0, 60.0, 9).len() > 2);
        assert!(c.wrap("", Face::Regular, 11.0, 60.0, 1).is_empty());
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    fn com() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
    }

    /// Imagem w×h de uma cor, com um quadrado de outra cor no meio.
    fn target(w: u32, h: u32, mark: u32) -> Image {
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let inside = x.abs_diff(w / 2) < mark && y.abs_diff(h / 2) < mark;
                img.px[i..i + 4].copy_from_slice(if inside { &[0, 0, 255, 255] } else { &[255, 160, 60, 255] });
            }
        }
        img
    }

    fn red_box(img: &Image) -> (u32, u32, u32, u32) {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..img.h {
            for x in 0..img.w {
                let i = ((y * img.w + x) * 4) as usize;
                if img.px[i + 2] > 200 && img.px[i] < 60 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
        (x0, y0, x1, y1)
    }

    #[test]
    fn cover_keeps_the_middle_centered() {
        com();
        // 16:9 para uma área quadrada e para uma larga: o meio continua no meio
        for (w, h) in [(158, 158), (360, 250), (250, 360)] {
            let out = fit_cover(&target(1280, 720, 60), w, h);
            assert_eq!((out.w, out.h), (w, h));
            let (x0, y0, x1, y1) = red_box(&out);
            assert!((x0 + x1).abs_diff(w - 1) <= 2 && (y0 + y1).abs_diff(h - 1) <= 2, "{w}x{h}: {:?}", (x0, y0, x1, y1));
        }
    }

    #[test]
    fn letterbox_bars_are_trimmed() {
        // um vídeo 16:9 (480 × 270) no meio de uma miniatura 4:3 (480 × 360) com faixas pretas
        let mut img = Image::new(480, 360);
        img.over(&target(480, 270, 20), 0, 45);
        for p in img.px.chunks_mut(4) {
            p[3] = 255;
        }
        let t = trim_bars(&img);
        assert_eq!((t.w, t.h), (480, 270));
        // sem faixas: fica igual
        let plain = target(300, 300, 30);
        assert_eq!((trim_bars(&plain).w, trim_bars(&plain).h), (300, 300));
        // cena escura encostada na faixa de baixo: tira só o tanto das faixas, dos dois lados
        let mut night = img.clone();
        for p in night.px[(360 - 70) * 480 * 4..(360 - 45) * 480 * 4].chunks_mut(4) {
            p[..3].copy_from_slice(&[5, 5, 5]);
        }
        let t = trim_bars(&night);
        assert_eq!((t.w, t.h), (480, 270));
    }

    /// Uma faixa clara no meio de uma imagem preta (como a capa do "AM", do Arctic Monkeys).
    fn dark_with_band(w: u32, h: u32, band: u32) -> Image {
        let mut img = Image::new(w, h);
        img.over(&target(w, band, 10), 0, ((h - band) / 2) as i32);
        for p in img.px.chunks_mut(4) {
            p[3] = 255;
        }
        img
    }

    #[test]
    fn dark_covers_are_not_cropped() {
        // capa quadrada de música, preta em cima e embaixo: inteira (antes virava uma tira)
        let t = trim_bars(&dark_with_band(300, 300, 100));
        assert_eq!((t.w, t.h), (300, 300));
        // não quadrada, mas o escuro passa de 1/4 dos dois lados: é a imagem, não faixa
        let t = trim_bars(&dark_with_band(400, 300, 100));
        assert_eq!((t.w, t.h), (400, 300));
    }
}

#[cfg(test)]
mod embedded_font_tests {
    use super::*;

    #[test]
    fn fonts_are_embedded() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        with(|gfx| {
            let collection = gfx.embedded.as_ref().expect("as fontes carregaram");
            for family in [WIDGET_FAMILY, UI_FAMILY] {
                let name = wide(family);
                let (mut index, mut exists) = (0u32, windows::core::BOOL(0));
                unsafe { collection.FindFamilyName(PCWSTR(name.as_ptr()), &mut index, &mut exists).unwrap() };
                assert!(exists.as_bool(), "{family}");
            }
        });
        // e o texto sai mesmo nelas, e nos pesos pedidos: os widgets (Geist) e as janelas (Inter)
        // têm larguras diferentes, e a largura muda de um peso para outro
        let c = Canvas::new(10, 10, 1.0);
        let w = |face| c.text_width("Uso diário 46%", face, 20.0);
        assert_ne!(w(Face::Regular), w(Face::UiRegular));
        assert_ne!(w(Face::Regular), w(Face::Semibold));
        assert_ne!(w(Face::NumbersExtraLight), w(Face::NumbersMedium));
    }
}

#[cfg(test)]
mod glow_tests {
    use super::*;

    fn com() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
    }

    /// Os cantos contínuos: começam a curvar antes do redondo comum (1,6 vezes o raio), passam
    /// pelo mesmo ponto na diagonal e, sem espaço, viram o redondo comum.
    #[test]
    fn corners_are_continuous_like_the_mac() {
        let k = corner(40.0, 100.0);
        assert!((k.p - 64.0).abs() < 1e-3, "{k:?}");
        assert!(k.a > 0.0 && k.b > 0.0 && k.c > 0.0 && k.d > 0.0, "{k:?}");
        let k = corner(10.0, 10.0);
        assert!((k.p - 10.0).abs() < 1e-4 && k.c.abs() < 1e-4 && k.d.abs() < 1e-4, "{k:?}");
        com();
        let mut c = Canvas::new(200, 200, 1.0);
        c.fill_round_rect(0.0, 0.0, 200.0, 200.0, 40.0, Rgba(255, 255, 255, 255));
        let img = c.finish();
        let alpha = |x: u32, y: u32| img.px[((y * img.w + x) * 4 + 3) as usize];
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(100, 100), 255);
        // a 38 px da quina, o redondo comum já seria reto (quase opaco); o contínuo ainda curva
        assert!(alpha(38, 0) < 200, "{}", alpha(38, 0));
        // depois de 1,6 raio, reto
        assert_eq!(alpha(70, 0), 255);
        // no meio do canto, o mesmo ponto do redondo comum (40 - 40/√2 ≈ 11,7 px da quina)
        assert_eq!(alpha(9, 9), 0);
        assert_eq!(alpha(15, 15), 255);
        // raios pequenos: o redondo comum (barras de 2 px de raio)
        let mut c = Canvas::new(40, 10, 1.0);
        c.fill_round_rect(0.0, 0.0, 40.0, 4.0, 2.0, Rgba(255, 255, 255, 255));
        assert_eq!(c.finish().px[((1 * 40 + 20) * 4 + 3) as usize], 255);
    }

    /// Todos os dígitos têm a mesma largura (números "tabulares"), na Geist, na Inter e na fonte do
    /// Windows: um número mudando (o relógio, a porcentagem, o tempo restante) não faz o resto
    /// do texto tremer.
    #[test]
    fn digits_have_the_same_width() {
        com();
        let c = Canvas::new(10, 10, 1.0);
        for face in [Face::NumbersExtraLight, Face::NumbersLight, Face::NumbersMedium, Face::Regular, Face::Semibold, Face::UiRegular, Face::Numbers] {
            let widths: Vec<f32> = (0..10).map(|d| c.text_width(&d.to_string(), face, 30.0)).collect();
            assert!(widths.iter().all(|w| (w - widths[0]).abs() < 0.01), "{face:?}: {widths:?}");
            assert!((c.text_width("11:11", face, 30.0) - c.text_width("00:00", face, 30.0)).abs() < 0.01, "{face:?}");
        }
    }

    /// A escala em volta de um ponto (o cartão afundando ao apertar): o centro fica, as bordas
    /// entram.
    #[test]
    fn scale_about_a_point() {
        com();
        let mut c = Canvas::new(100, 100, 1.0);
        c.scale_about(50.0, 50.0, 0.9);
        c.fill_round_rect(0.0, 0.0, 100.0, 100.0, 0.0, Rgba(255, 255, 255, 255));
        c.reset_transform();
        c.fill_round_rect(0.0, 98.0, 2.0, 100.0, 0.0, Rgba(255, 255, 255, 255));
        let img = c.finish();
        let alpha = |x: u32, y: u32| img.px[((y * img.w + x) * 4 + 3) as usize];
        assert_eq!(alpha(50, 50), 255);
        assert_eq!(alpha(2, 50), 0, "a borda entrou 5 px");
        assert_eq!(alpha(7, 50), 255);
        // depois de reset_transform, de volta ao normal
        assert_eq!(alpha(0, 99), 255);
    }

    #[test]
    fn the_glow_is_brighter_near_the_mouse_and_fades_away() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let mut c = Canvas::new(400, 200, 1.0);
        c.glow_round_rect(0.0, 0.0, 400.0, 200.0, 26.0, 60.0, 0.0, 150.0, Rgba(255, 255, 255, 150), 1.2, 0.0);
        let img = c.finish();
        let alpha = |x: u32, y: u32| img.px[((y * img.w + x) * 4 + 3) as usize];
        // forte em cima, perto do mouse; nada do outro lado, longe dele
        assert!(alpha(60, 0) > 60, "{}", alpha(60, 0));
        assert!(alpha(250, 0) < alpha(120, 0));
        assert_eq!(alpha(399, 199), 0);
        // e o meio do cartão fica limpo (o traço é só na borda)
        assert_eq!(alpha(200, 100), 0);
    }

    /// Prévia da luz do mouse na borda, em três posições (%TEMP%\brilho_borda.png):
    ///   cargo test --release glow_sheet -- --ignored --nocapture
    #[test]
    #[ignore]
    fn glow_sheet() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let s = 2.0;
        let mut c = Canvas::new((1060.0 * s) as u32, (200.0 * s) as u32, s);
        c.fill_round_rect(0.0, 0.0, 1060.0, 200.0, 0.0, Rgba::rgb(30, 28, 50));
        for (i, (mx, my)) in [(40.0, 10.0), (300.0, 80.0), (170.0, 150.0)].into_iter().enumerate() {
            let x0 = 20.0 + i as f32 * 345.0;
            c.fill_round_rect(x0, 20.0, x0 + 320.0, 174.0, 26.0, Rgba(58, 62, 92, 220));
            c.stroke_round_rect(x0, 20.0, x0 + 320.0, 174.0, 26.0, Rgba(255, 255, 255, 40), 1.0);
            c.glow_round_rect(x0, 20.0, x0 + 320.0, 174.0, 26.0, x0 + mx, 20.0 + my, 150.0, Rgba(255, 255, 255, 150), 1.2, 0.07);
            c.fill_circle(x0 + mx, 20.0 + my, 2.0, Rgba::rgb(255, 200, 0));
        }
        let path = std::env::temp_dir().join("brilho_borda.png");
        save_png(&c.finish(), &path).unwrap();
        println!("{}", path.display());
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    fn com() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
    }

    /// Os textos guardados dão as mesmas medidas, ao centésimo de pixel, que medir de novo: em
    /// cada fonte, em tamanhos quebrados, com acentos, ícones e o "…".
    #[test]
    fn cached_text_measures_match_measuring_again() {
        com();
        with(|gfx| {
            for face in [Face::Regular, Face::Semibold, Face::Numbers, Face::NumbersMedium, Face::Symbol, Face::Icons, Face::UiSemibold] {
                for px in [9.0, 13.75, 22.5, 61.0] {
                    for text in ["Florianópolis", "23°", "12:07", "\u{e995}", "Uso diário 46%…", " "] {
                        let fresh = gfx.measure_now(text, face, px);
                        for _ in 0..2 {
                            let kept = gfx.measure(text, face, px);
                            assert_eq!((kept.width, kept.baseline, kept.ink_top, kept.ink_bottom), (fresh.width, fresh.baseline, fresh.ink_top, fresh.ink_bottom), "{face:?} {px} {text:?}");
                        }
                    }
                }
            }
            assert!(gfx.layouts.borrow().len() <= LAYOUTS);
        });
    }

    /// Uma imagem guardada (`Kept`) vai para a placa de vídeo uma vez só, por mais quadros que a
    /// desenhem, e sai de lá quando a última cópia some; na tela em memória, desenha o mesmo que
    /// uma imagem comum.
    #[test]
    fn kept_images_are_sent_once_and_freed() {
        com();
        let mut img = Image::new(40, 30);
        for (i, p) in img.px.chunks_exact_mut(4).enumerate() {
            p.copy_from_slice(&[(i % 256) as u8, 90, 200, 255]);
        }
        let kept = Kept::new(img.clone());
        let mut a = Canvas::new(60, 50, 1.0);
        a.image(&img, 7.0, 9.0);
        let mut b = Canvas::new(60, 50, 1.0);
        b.image_kept(&kept, 7.0, 9.0);
        assert!(a.finish().px == b.finish().px, "na tela em memória, igual a uma imagem comum");
        if !crate::gfx::gpu::available() {
            return;
        }
        let id = kept.id();
        let count = || GPU_BITMAPS.with(|kept| kept.borrow().iter().filter(|entry| entry.id == id).count());
        for _ in 0..5 {
            crate::gfx::gpu::draw_offscreen(60, 50, 1.0, |c| c.image_kept(&kept, 7.0, 9.0)).unwrap();
        }
        assert_eq!(count(), 1, "enviada uma vez só");
        let copy = kept.clone();
        drop(kept);
        assert_eq!(count(), 1, "ainda há uma cópia");
        drop(copy);
        assert_eq!(count(), 0, "solta da placa de vídeo");
    }
}