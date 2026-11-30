//! Ícones desenhados como caminhos SVG (numa grade de 24, como os do mockup), em vez dos da fonte
//! do Windows: o traço fica fino e igual em todos, e dá para preencher (o raio da carga).
//!
//! O caminho vira linhas (os arcos e as curvas em pedacinhos) uma vez só e fica guardado.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::gfx::{Canvas, Fill};
use crate::ui::theme::Rgba;

/// Um pedaço do caminho: os pontos e se ele fecha.
pub type Part = (Vec<(f32, f32)>, bool);

// ---------- os ícones de traço (grade de 24) ----------
/// o raio da carga (preenchido)
pub const BOLT: &str = "M13.4 2.3 5.3 13.2a.7.7 0 0 0 .6 1.1h4.9l-1.1 7a.5.5 0 0 0 .9.4l8.1-10.9a.7.7 0 0 0-.6-1.1h-4.9l1.1-7a.5.5 0 0 0-.9-.4z";
/// o ✓ da carga completa
pub const CHECK: &str = "M5 12.5l4.5 4.5L19 7.5";

thread_local! {
    static CACHE: RefCell<HashMap<&'static str, Rc<Vec<Part>>>> = RefCell::new(HashMap::new());
    static GLYPHS: RefCell<HashMap<Glyph, Rc<Built>>> = RefCell::new(HashMap::new());
}

// ---------- os ícones preenchidos (como os SF Symbols do macOS) ----------
//
// Os aparelhos da bateria, desenhados como os símbolos do macOS: formas cheias, de cantos
// redondos, com os detalhes vazados (as teclas, a roda do mouse, os botões do controle) em vez de
// contornos finos. Cada um é uma forma preenchida pela regra par-ímpar (um contorno dentro de
// outro vira furo) e, às vezes, um traço (o arco do fone).

/// Um ícone preenchido de aparelho.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    Laptop,
    Keyboard,
    Mouse,
    Headphones,
    Gamepad,
    Speaker,
    Phone,
    Pen,
    /// um aparelho que não se sabe o que é: uma bateria
    Battery,
}

impl Glyph {
    /// todos (para os testes e a folha de ícones da prévia)
    #[cfg(test)]
    pub const ALL: [Glyph; 9] = [Glyph::Laptop, Glyph::Keyboard, Glyph::Mouse, Glyph::Headphones, Glyph::Gamepad, Glyph::Speaker, Glyph::Phone, Glyph::Pen, Glyph::Battery];
}

/// O ícone pronto para desenhar, na grade de 24: os contornos preenchidos juntos (par-ímpar) e os
/// traços, com a espessura deles.
pub struct Built {
    pub fill: Vec<Vec<(f32, f32)>>,
    pub stroke: Vec<Part>,
    pub stroke_w: f32,
}

/// Quantos pedacinhos em cada canto arredondado e no círculo inteiro (o bastante para ficarem
/// lisos nos tamanhos dos ícones, de 11 a 20 pt).
const CORNER_STEPS: usize = 6;
const CIRCLE_STEPS: usize = 28;

/// Um retângulo de cantos de raio `r`, de (x0, y0) a (x1, y1), em pontos ao longo da borda.
fn round_rect(x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> Vec<(f32, f32)> {
    let r = r.min((x1 - x0) / 2.0).min((y1 - y0) / 2.0);
    // os centros dos cantos e o ângulo em que cada um começa (sentido horário, a partir do de cima
    // à direita)
    let corners = [(x1 - r, y0 + r, -90.0f32), (x1 - r, y1 - r, 0.0), (x0 + r, y1 - r, 90.0), (x0 + r, y0 + r, 180.0)];
    let mut pts = Vec::with_capacity(4 * (CORNER_STEPS + 1));
    for (cx, cy, from) in corners {
        for step in 0..=CORNER_STEPS {
            let angle = (from + 90.0 * step as f32 / CORNER_STEPS as f32).to_radians();
            pts.push((cx + r * angle.cos(), cy + r * angle.sin()));
        }
    }
    pts
}

/// Um círculo de centro (cx, cy) e raio `r`.
fn circle(cx: f32, cy: f32, r: f32) -> Vec<(f32, f32)> {
    (0..CIRCLE_STEPS).map(|step| step as f32 / CIRCLE_STEPS as f32 * std::f32::consts::TAU).map(|angle| (cx + r * angle.cos(), cy + r * angle.sin())).collect()
}

/// Uma cruz (o direcional do controle) de centro (cx, cy): braços de `arm` do centro até a ponta
/// e de largura `2 * half`.
fn cross(cx: f32, cy: f32, arm: f32, half: f32) -> Vec<(f32, f32)> {
    [(-half, -arm), (half, -arm), (half, -half), (arm, -half), (arm, half), (half, half), (half, arm), (-half, arm), (-half, half), (-arm, half), (-arm, -half), (-half, -half)]
        .iter()
        .map(|&(dx, dy)| (cx + dx, cy + dy))
        .collect()
}

/// O arco do fone, por cima da cabeça (em traço).
const HEADPHONE_BAND: &str = "M4.6 15V12.2a7.4 7.4 0 0 1 14.8 0V15";

/// O corpo do controle (o contorno do SVG, cheio).
const GAMEPAD_BODY: &str = "M7.4 6.2h9.2a4.4 4.4 0 0 1 4.3 3.6l1.05 5.6a2.6 2.6 0 0 1-4.45 2.3l-2-2.1h-7l-2 2.1a2.6 2.6 0 0 1-4.45-2.3l1.05-5.6a4.4 4.4 0 0 1 4.3-3.6z";

/// A caneta deitada (a ponta na origem, apontando para a esquerda): a ponta em cone até `PEN_CONE`
/// e o corpo, de meia largura `PEN_HALF`, até `PEN_LENGTH`, com o fim arredondado.
const PEN_CONE: f32 = 4.6;
const PEN_HALF: f32 = 1.75;
const PEN_LENGTH: f32 = 22.0;

/// A caneta na diagonal, com a ponta embaixo à esquerda (como a `applepencil`): a de pé, girada.
fn pen() -> Vec<(f32, f32)> {
    let mut flat = vec![(0.0, 0.0), (PEN_CONE, -PEN_HALF)];
    // o fim arredondado: meia volta de cima para baixo
    let end = PEN_LENGTH - PEN_HALF;
    for step in 0..=CORNER_STEPS * 2 {
        let angle = (-90.0 + 180.0 * step as f32 / (CORNER_STEPS * 2) as f32).to_radians();
        flat.push((end + PEN_HALF * angle.cos(), PEN_HALF * angle.sin()));
    }
    flat.push((PEN_CONE, PEN_HALF));
    // gira 45° (a ponta vai para baixo à esquerda) e centra na grade
    let (cos, sin) = (std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2);
    let mid = PEN_LENGTH / 2.0;
    flat.iter().map(|&(x, y)| (12.0 + (x - mid) * cos - y * sin, 12.0 + (x - mid) * sin + y * cos)).collect()
}

/// Monta o ícone na grade de 24.
fn build(glyph: Glyph) -> Built {
    let mut stroke = Vec::new();
    let mut stroke_w = 0.0;
    let fill = match glyph {
        // a tela (uma moldura) e a base, mais larga
        Glyph::Laptop => vec![round_rect(4.0, 4.6, 20.0, 15.6, 1.8), round_rect(5.7, 6.3, 18.3, 13.9, 0.5), round_rect(1.4, 16.6, 22.6, 18.8, 1.1)],
        // o corpo com as teclas vazadas: duas fileiras e a barra de espaço
        Glyph::Keyboard => {
            let mut parts = vec![round_rect(1.4, 5.8, 22.6, 18.2, 2.6)];
            let (key, gap) = (2.0, 1.4);
            for (count, y) in [(5, 8.3), (4, 11.5)] {
                let width = count as f32 * key + (count - 1) as f32 * gap;
                let x0 = 12.0 - width / 2.0;
                for i in 0..count {
                    let x = x0 + i as f32 * (key + gap);
                    parts.push(round_rect(x, y, x + key, y + key, 0.5));
                }
            }
            parts.push(round_rect(7.6, 14.7, 16.4, 16.2, 0.75));
            parts
        }
        // o corpo em cápsula com a roda vazada
        Glyph::Mouse => vec![round_rect(6.4, 2.4, 17.6, 21.6, 5.6), round_rect(11.1, 5.4, 12.9, 9.9, 0.9)],
        // as conchas cheias e o arco em traço
        Glyph::Headphones => {
            stroke = parse(HEADPHONE_BAND);
            stroke_w = 1.9;
            vec![round_rect(3.0, 13.0, 8.4, 21.2, 1.8), round_rect(15.6, 13.0, 21.0, 21.2, 1.8)]
        }
        // o corpo com o direcional e os dois botões vazados
        Glyph::Gamepad => {
            let body = parse(GAMEPAD_BODY).into_iter().map(|(pts, _)| pts).next().unwrap_or_default();
            vec![body, cross(7.7, 11.0, 2.3, 0.75), circle(16.0, 12.3, 1.05), circle(18.1, 10.1, 1.05)]
        }
        // o gabinete com o alto-falante grande (um anel) e o pequeno vazados
        Glyph::Speaker => vec![round_rect(5.4, 1.8, 18.6, 22.2, 2.8), circle(12.0, 14.6, 4.0), circle(12.0, 14.6, 1.7), circle(12.0, 6.9, 1.5)],
        // a moldura, a tela vazada e a ilha
        Glyph::Phone => vec![round_rect(6.1, 1.6, 17.9, 22.4, 3.1), round_rect(7.6, 3.1, 16.4, 20.9, 1.7), round_rect(10.3, 4.3, 13.7, 5.6, 0.65)],
        Glyph::Pen => vec![pen()],
        // a pilha: a moldura, a carga dentro e o polo
        Glyph::Battery => vec![round_rect(1.8, 7.6, 19.4, 16.4, 2.7), round_rect(3.4, 9.2, 17.8, 14.8, 1.4), round_rect(4.8, 10.6, 13.2, 13.4, 0.7), round_rect(20.2, 10.2, 22.0, 13.8, 0.9)],
    };
    Built { fill, stroke, stroke_w }
}

/// O ícone pronto (montado na primeira vez e guardado).
pub fn built(glyph: Glyph) -> Rc<Built> {
    GLYPHS.with(|cache| cache.borrow_mut().entry(glyph).or_insert_with(|| Rc::new(build(glyph))).clone())
}

/// Um ícone preenchido de `size` centrado em (cx, cy).
pub fn glyph(c: &mut Canvas, glyph: Glyph, cx: f32, cy: f32, size: f32, color: Rgba) {
    let unit = size / 24.0;
    let place = |pts: &[(f32, f32)]| -> Vec<(f32, f32)> { pts.iter().map(|&(x, y)| (cx + (x - 12.0) * unit, cy + (y - 12.0) * unit)).collect() };
    let shape = built(glyph);
    let fill: Vec<Vec<(f32, f32)>> = shape.fill.iter().map(|pts| place(pts)).collect();
    c.fill_shape(&fill, Fill::Solid(color));
    for (pts, closed) in &shape.stroke {
        c.line_with(&place(pts), Fill::Solid(color), shape.stroke_w * unit, *closed);
    }
}

/// O caminho em linhas (guardado depois da primeira vez).
pub fn parts(path: &'static str) -> Rc<Vec<Part>> {
    CACHE.with(|cache| cache.borrow_mut().entry(path).or_insert_with(|| Rc::new(parse(path))).clone())
}

/// Um ícone de `size` centrado em (cx, cy), no traço `stroke` (na grade de 24) ou preenchido
/// (`stroke` 0).
pub fn icon(c: &mut Canvas, path: &'static str, cx: f32, cy: f32, size: f32, color: Rgba, stroke: f32) {
    // quanto vale uma unidade da grade de 24
    let unit = size / 24.0;
    for (pts, closed) in parts(path).iter() {
        let pts: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| (cx + (x - 12.0) * unit, cy + (y - 12.0) * unit)).collect();
        if stroke > 0.0 {
            c.line_with(&pts, Fill::Solid(color), stroke * unit, *closed);
        } else {
            c.polygon(&pts, color);
        }
    }
}

/// Os números e comandos de um caminho SVG ("M5 5.5h14", ".7.7", "-1.3").
fn tokens(path: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let bytes = path.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch.is_ascii_alphabetic() {
            out.push(Tok::Cmd(ch));
            i += 1;
        } else if ch.is_ascii_digit() || ch == '.' || ch == '-' || ch == '+' {
            // um número: até o próximo sinal, o segundo ponto (".7.7" são dois) ou uma letra
            let start = i;
            i += 1;
            let mut dot = ch == '.';
            while i < bytes.len() {
                let next = bytes[i] as char;
                if next.is_ascii_digit() {
                    i += 1;
                } else if next == '.' && !dot {
                    dot = true;
                    i += 1;
                } else if (next == 'e' || next == 'E') && i + 1 < bytes.len() && !(bytes[i + 1] as char).is_ascii_alphabetic() {
                    i += 1;
                    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
                        i += 1;
                    }
                } else {
                    break;
                }
            }
            out.push(Tok::Num(path[start..i].parse().unwrap_or(0.0)));
        } else {
            i += 1;
        }
    }
    out
}

/// Um pedaço do caminho: uma letra de comando ou um número.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tok {
    Cmd(char),
    Num(f32),
}

/// O caminho SVG (M, L, H, V, A, C, Z, maiúsculos ou não) em pedaços de linha.
pub fn parse(path: &str) -> Vec<Part> {
    let toks = tokens(path);
    let mut out: Vec<Part> = Vec::new();
    let mut cur: Vec<(f32, f32)> = Vec::new();
    // onde a caneta está e onde o pedaço começou (para onde o Z volta)
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let (mut sx, mut sy) = (0.0f32, 0.0f32);
    let mut i = 0;
    let mut cmd = 'M';
    // o próximo número (e anda), ou None se vem um comando
    let num = |i: &mut usize| -> Option<f32> {
        match toks.get(*i) {
            Some(Tok::Num(value)) => {
                *i += 1;
                Some(*value)
            }
            _ => None,
        }
    };
    let flush = |cur: &mut Vec<(f32, f32)>, out: &mut Vec<Part>, closed: bool| {
        if cur.len() >= 2 {
            out.push((std::mem::take(cur), closed));
        } else {
            cur.clear();
        }
    };
    while i < toks.len() {
        if let Tok::Cmd(letter) = toks[i] {
            cmd = letter;
            i += 1;
            if letter == 'Z' || letter == 'z' {
                flush(&mut cur, &mut out, true);
                (x, y) = (sx, sy);
                continue;
            }
        }
        // (depois de um Z, o pedaço novo começa onde o outro fechou)
        if cur.is_empty() && !cmd.eq_ignore_ascii_case(&'M') {
            cur.push((x, y));
        }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        let start = i;
        match cmd.to_ascii_uppercase() {
            'M' => {
                let (Some(nx), Some(ny)) = (num(&mut i), num(&mut i)) else { break };
                flush(&mut cur, &mut out, false);
                (x, y) = (ox + nx, oy + ny);
                (sx, sy) = (x, y);
                cur.push((x, y));
                // os pares seguintes são linhas
                cmd = if rel { 'l' } else { 'L' };
            }
            'L' => {
                let (Some(nx), Some(ny)) = (num(&mut i), num(&mut i)) else { break };
                (x, y) = (ox + nx, oy + ny);
                cur.push((x, y));
            }
            'H' => {
                let Some(nx) = num(&mut i) else { break };
                x = ox + nx;
                cur.push((x, y));
            }
            'V' => {
                let Some(ny) = num(&mut i) else { break };
                y = oy + ny;
                cur.push((x, y));
            }
            'C' => {
                // curva de Bézier: dois pontos de controle e o fim, em 8 pedaços
                let args: Vec<f32> = (0..6).map_while(|_| num(&mut i)).collect();
                if args.len() < 6 {
                    break;
                }
                let (p0, p1, p2, p3) = ((x, y), (ox + args[0], oy + args[1]), (ox + args[2], oy + args[3]), (ox + args[4], oy + args[5]));
                for step in 1..=8 {
                    let t = step as f32 / 8.0;
                    let rest = 1.0 - t;
                    let weight = [rest * rest * rest, 3.0 * rest * rest * t, 3.0 * rest * t * t, t * t * t];
                    cur.push((weight[0] * p0.0 + weight[1] * p1.0 + weight[2] * p2.0 + weight[3] * p3.0, weight[0] * p0.1 + weight[1] * p1.1 + weight[2] * p2.1 + weight[3] * p3.1));
                }
                (x, y) = p3;
            }
            'A' => {
                // arco: raios, rotação, arco grande, sentido e o fim
                let args: Vec<f32> = (0..7).map_while(|_| num(&mut i)).collect();
                if args.len() < 7 {
                    break;
                }
                let (ex, ey) = (ox + args[5], oy + args[6]);
                arc_points(&mut cur, (x, y), (ex, ey), args[0], args[1], args[2], args[3] != 0.0, args[4] != 0.0);
                (x, y) = (ex, ey);
            }
            _ => break,
        }
        if i == start {
            break;
        }
    }
    flush(&mut cur, &mut out, false);
    out
}

/// O arco do SVG (do ponto atual a `to`) em pedacinhos de no máximo 15°.
#[allow(clippy::too_many_arguments)]
fn arc_points(out: &mut Vec<(f32, f32)>, from: (f32, f32), to: (f32, f32), rx: f32, ry: f32, rot: f32, large: bool, sweep: bool) {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx < 1e-6 || ry < 1e-6 || (from.0 - to.0).hypot(from.1 - to.1) < 1e-6 {
        out.push(to);
        return;
    }
    // (a conta do SVG: do ponto inicial e final para o centro e os ângulos)
    let phi = rot.to_radians();
    let (cp, sp) = (phi.cos(), phi.sin());
    let (dx, dy) = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
    let (x1, y1) = (cp * dx + sp * dy, -sp * dx + cp * dy);
    let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
    if lambda > 1.0 {
        rx *= lambda.sqrt();
        ry *= lambda.sqrt();
    }
    let num = (rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1).max(0.0);
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let mut coef = (num / den).sqrt();
    if large == sweep {
        coef = -coef;
    }
    let (cx1, cy1) = (coef * rx * y1 / ry, -coef * ry * x1 / rx);
    let (cx, cy) = (cp * cx1 - sp * cy1 + (from.0 + to.0) / 2.0, sp * cx1 + cp * cy1 + (from.1 + to.1) / 2.0);
    // o ângulo de um vetor (ux, uy) até outro (vx, vy)
    let angle_between = |ux: f32, uy: f32, vx: f32, vy: f32| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
    let t1 = angle_between(1.0, 0.0, (x1 - cx1) / rx, (y1 - cy1) / ry);
    let mut dt = angle_between((x1 - cx1) / rx, (y1 - cy1) / ry, (-x1 - cx1) / rx, (-y1 - cy1) / ry);
    if !sweep && dt > 0.0 {
        dt -= std::f32::consts::TAU;
    } else if sweep && dt < 0.0 {
        dt += std::f32::consts::TAU;
    }
    let pieces = ((dt.abs() / 15f32.to_radians()).ceil() as usize).max(2);
    for step in 1..=pieces {
        let angle = t1 + dt * step as f32 / pieces as f32;
        let (px, py) = (rx * angle.cos(), ry * angle.sin());
        out.push((cp * px - sp * py + cx, sp * px + cp * py + cy));
    }
    // (termina exatamente no ponto pedido)
    if let Some(last) = out.last_mut() {
        *last = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_split_like_the_svg() {
        assert_eq!(tokens("M13.4 2.3 5.3 13.2a.7.7 0 0 0 .6 1.1l-.6 1.7"), vec![
            Tok::Cmd('M'), Tok::Num(13.4), Tok::Num(2.3), Tok::Num(5.3), Tok::Num(13.2),
            Tok::Cmd('a'), Tok::Num(0.7), Tok::Num(0.7), Tok::Num(0.0), Tok::Num(0.0), Tok::Num(0.0), Tok::Num(0.6), Tok::Num(1.1),
            Tok::Cmd('l'), Tok::Num(-0.6), Tok::Num(1.7),
        ]);
    }

    /// Cada comando chega aonde devia: linhas, horizontais, verticais, relativos, os pares a mais
    /// depois do M (linhas) e o Z voltando ao começo.
    #[test]
    fn paths_end_where_the_svg_ends() {
        let p = parse("M2 3h4v5l-2 1H1V2z");
        assert_eq!(p.len(), 1);
        assert_eq!(p[0], (vec![(2.0, 3.0), (6.0, 3.0), (6.0, 8.0), (4.0, 9.0), (1.0, 9.0), (1.0, 2.0)], true));
        let p = parse("M13.4 2.3 5.3 13.2");
        assert_eq!(p[0].0, vec![(13.4, 2.3), (5.3, 13.2)]);
        // um ponto ("h.01") vira um traço curtinho (a ponta redonda desenha o ponto)
        let p = parse("M6 9.6h.01M9 9.6h.01");
        assert_eq!(p.len(), 2);
    }

    /// Meia volta de raio 8 (a do fone): passa pelo alto e termina no outro lado.
    #[test]
    fn arcs_go_around_the_right_way() {
        let p = parse("M4 12a8 8 0 0 1 16 0");
        let pts = &p[0].0;
        assert_eq!(*pts.last().unwrap(), (20.0, 12.0));
        let top = pts.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        assert!((top - 4.0).abs() < 0.05, "o alto do arco: {top}");
        // o canto arredondado de 1,5 do notebook: fica dentro do quadrado do canto
        let p = parse("M5 5.5h14a1.5 1.5 0 0 1 1.5 1.5");
        for &(x, y) in &p[0].0[2..] {
            assert!((19.0..=20.5).contains(&x) && (5.5..=7.0).contains(&y), "{x},{y}");
        }
    }

    /// Os ícones preenchidos ficam dentro da grade de 24 (com 1 de folga em volta), centrados nela
    /// (o meio da tinta a no máximo 1,5 do meio da grade) e ocupando boa parte dela (nenhum
    /// sai pequeno perto dos outros); e o do controle tem o corpo e os três furos.
    #[test]
    fn glyphs_fill_the_grid_and_stay_inside() {
        for glyph in Glyph::ALL {
            let shape = build(glyph);
            let pts: Vec<(f32, f32)> = shape.fill.iter().flatten().copied().chain(shape.stroke.iter().flat_map(|(pts, _)| pts.iter().copied())).collect();
            let (x0, x1) = pts.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.0), hi.max(p.0)));
            let (y0, y1) = pts.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.1), hi.max(p.1)));
            assert!(x0 >= 1.0 && y0 >= 1.0 && x1 <= 23.0 && y1 <= 23.0, "{glyph:?}: {x0},{y0} a {x1},{y1}");
            let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            assert!((mx - 12.0).abs() <= 1.5 && (my - 12.0).abs() <= 1.5, "{glyph:?}: o meio em {mx},{my}");
            assert!((x1 - x0).max(y1 - y0) >= 15.0, "{glyph:?}: pequeno ({}×{})", x1 - x0, y1 - y0);
        }
        assert_eq!(build(Glyph::Gamepad).fill.len(), 4);
    }

    /// Todos os ícones leem até o fim (nenhum comando que o leitor não conhece).
    #[test]
    fn every_icon_parses() {
        for d in [GAMEPAD_BODY, HEADPHONE_BAND, BOLT, CHECK] {
            let p = parse(d);
            assert!(!p.is_empty(), "{d}");
            for (pts, _) in p {
                for (x, y) in pts {
                    assert!((-0.5..=24.5).contains(&x) && (-0.5..=24.5).contains(&y), "{d}: {x},{y}");
                }
            }
        }
    }
}
