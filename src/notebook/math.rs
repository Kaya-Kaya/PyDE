//! Typeset a single restricted math box with Tectonic's in-memory XeTeX pass.
mod font;
mod xdv;
use anyhow::{Context, Result, ensure};
use tectonic::{
    config::PersistentConfig,
    driver::{OutputFormat, PassSetting, ProcessingSessionBuilder},
    status::NoopStatusBackend,
};

pub(crate) const EM: f32 = 48.;
fn pixels(sp: i32) -> f32 {
    sp as f32 * EM / (10. * 65536.)
}

struct Mark {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    mask: Vec<u8>,
}

pub(crate) struct Equation {
    pub width: u32,
    pub height: u32,
    pub baseline: i32,
    pub alpha: Vec<u8>,
}

pub(crate) fn render(tex: &str, display: bool) -> Result<Equation> {
    ensure!(supported(tex), "unsupported math source");
    let (marks, baseline) = xdv::draw(&layout(tex, display)?)?;
    let left = marks.iter().map(|m| m.x).min().context("empty equation")?;
    let top = marks.iter().map(|m| m.y).min().unwrap().min(baseline);
    let width = marks.iter().map(|m| m.x + m.width).max().unwrap() - left;
    let height = marks
        .iter()
        .map(|m| m.y + m.height)
        .max()
        .unwrap()
        .max(baseline)
        - top;
    ensure!(
        (1..=8192).contains(&width) && (1..=4096).contains(&height) && width * height <= 4_000_000,
        "oversized equation"
    );
    let mut alpha = vec![0u8; (width * height) as usize];
    for mark in marks {
        for y in 0..mark.height {
            let start = ((mark.y - top + y) * width + mark.x - left) as usize;
            for x in 0..mark.width {
                let pixel = &mut alpha[start + x as usize];
                *pixel = (*pixel).max(
                    mark.mask
                        .get((y * mark.width + x) as usize)
                        .copied()
                        .unwrap_or(255),
                );
            }
        }
    }
    Ok(Equation {
        width: width as u32,
        height: height as u32,
        baseline: baseline - top,
        alpha,
    })
}

// Markdown is untrusted and rendered on open. Accept a vocabulary of math
// commands, never arbitrary document commands, user macros or file primitives.
pub(crate) fn supported(mut tex: &str) -> bool {
    const COMMANDS: &str = "
        alpha beta gamma delta epsilon varepsilon zeta eta theta vartheta iota kappa varkappa lambda mu nu
        xi omicron pi varpi rho varrho sigma varsigma tau upsilon phi varphi chi psi omega
        Gamma Delta Theta Lambda Xi Pi Sigma Upsilon Phi Psi Omega
        frac dfrac tfrac cfrac binom dbinom tbinom sqrt over atop choose
        sum prod coprod int iint iiint iiiint oint idotsint bigcup bigcap bigoplus bigotimes bigvee bigwedge
        lim limsup liminf sup inf min max det gcd mod bmod pmod arg log ln lg exp dim ker hom deg
        sin cos tan cot sec csc arcsin arccos arctan sinh cosh tanh coth Pr operatorname
        left right middle big Big bigg Bigg bigl bigr Bigl Bigr biggl biggr Biggl Biggr
        langle rangle lceil rceil lfloor rfloor lvert rvert lVert rVert vert Vert mid parallel
        mathbb mathbf mathrm mathit mathcal mathsf mathtt mathfrak mathnormal boldsymbol
        text textrm textnormal textbf textit textsf texttt mbox substack overset underset
        displaystyle textstyle scriptstyle scriptscriptstyle limits nolimits
        quad qquad dots ldots cdots vdots ddots cdot times div pm mp ast star circ bullet
        le leq ge geq neq ne approx simeq sim cong equiv propto ll gg not in notin ni
        subset subseteq supset supseteq subsetneq supsetneq emptyset varnothing
        cap cup setminus complement forall exists nexists neg wedge vee land lor implies iff
        mapsto to gets rightarrow leftarrow leftrightarrow Rightarrow Leftarrow Leftrightarrow
        longrightarrow longleftarrow longleftrightarrow Longrightarrow Longleftarrow Longleftrightarrow
        uparrow downarrow infty partial nabla ell hbar Re Im aleph prime angle triangle
        perp top bot therefore because oplus otimes odot bigcirc boxed
        hat widehat bar overline underline overbrace underbrace vec dot ddot tilde widetilde
        acute grave breve check overrightarrow overleftarrow phantom vphantom hphantom
    ";
    if tex.trim().is_empty() || tex.len() > 4096 || !tex.is_ascii() || tex.contains("^^") {
        return false;
    }
    let mut groups = 0;
    let mut environments = Vec::new();
    while let Some(&ch) = tex.as_bytes().first() {
        tex = &tex[1..];
        match ch {
            b'\\' => {
                let n = tex.bytes().take_while(u8::is_ascii_alphabetic).count();
                if n == 0 {
                    if !tex.starts_with([
                        '\\', ',', ';', ':', '!', ' ', '|', '{', '}', '%', '&', '_', '#', '$',
                    ]) {
                        return false;
                    }
                    tex = &tex[1..];
                    continue;
                }
                let command = &tex[..n];
                tex = &tex[n..];
                if matches!(command, "begin" | "end") {
                    let Some((name, rest)) = tex.strip_prefix('{').and_then(|s| s.split_once('}'))
                    else {
                        return false;
                    };
                    if !matches!(
                        name,
                        "matrix"
                            | "pmatrix"
                            | "bmatrix"
                            | "Bmatrix"
                            | "vmatrix"
                            | "Vmatrix"
                            | "smallmatrix"
                            | "cases"
                            | "aligned"
                            | "gathered"
                            | "split"
                    ) {
                        return false;
                    }
                    if command == "begin" {
                        environments.push((name, groups));
                    } else if environments.pop() != Some((name, groups)) {
                        return false;
                    }
                    tex = rest;
                } else if !COMMANDS
                    .split_ascii_whitespace()
                    .any(|word| word == command)
                {
                    return false;
                }
            }
            b'{' => groups += 1,
            b'}' if groups > 0 => groups -= 1,
            b'}' | b'%' | b'#' | b'$' | b'~' => return false,
            b'&' if environments.is_empty() => return false,
            b'\t' | b'\n' | b'\r' | b' '..=b'~' => (),
            _ => return false,
        }
        if groups + environments.len() > 32 {
            return false;
        }
    }
    groups == 0 && environments.is_empty()
}

fn layout(tex: &str, display: bool) -> Result<Vec<u8>> {
    let style = if display {
        r"\displaystyle"
    } else {
        r"\textstyle"
    };
    let source = format!(
        r"\documentclass{{article}}
\usepackage{{amsmath,amssymb}}
\begin{{document}}
\setbox0=\hbox{{${style} {tex}$}}
\shipout\hbox{{\special{{pyde:baseline}}\box0}}
\end{{document}}"
    );
    let config = PersistentConfig::default();
    let root = tempfile::tempdir()?;
    let mut status = NoopStatusBackend::default();
    let mut builder = ProcessingSessionBuilder::default();
    builder
        .bundle(config.default_bundle(false)?)
        .format_cache_path(config.format_cache_path()?)
        .format_name("latex")
        .primary_input_buffer(source.as_bytes())
        .tex_input_name("equation.tex")
        .filesystem_root(root.path())
        .shell_escape_disabled()
        .pass(PassSetting::Tex)
        .output_format(OutputFormat::Xdv)
        .do_not_write_output_files();
    let mut session = builder.create(&mut status)?;
    session.run(&mut status)?;
    Ok(session
        .into_file_data()
        .remove("equation.xdv")
        .context("no equation layout")?
        .data)
}

#[test]
fn markdown_math_restricts_tex_input() {
    for source in [
        r"E=mc^2",
        r"\sqrt{1+x^2}",
        r"\begin{pmatrix}1&2\\3&4\end{pmatrix}",
        r"\text{profit: } 25\%",
    ] {
        assert!(supported(source), "{source}");
    }
    for source in [
        r"\input{a}",
        r"\write18{a}",
        r"\csname input\endcsname",
        r"\begin{document}",
        r"\def\x{y}",
        r"^^5cinput",
        r"\end{matrix}",
        r"\frac{a}{b",
        r"x$y",
        r"\special{a}",
        r"\usepackage{physics}",
    ] {
        assert!(!supported(source), "{source}");
    }
    assert!(!supported(&"x".repeat(4097)));
}

#[test]
#[ignore = "downloads the Tectonic format and AMS files on first use"]
fn equation_layout() {
    let eq = render(r"\frac{\alpha}{\mathbb{R}}+\sum_{i=1}^n i", true).unwrap();
    assert!(eq.alpha.contains(&255));
    assert!(eq.baseline > 0 && eq.baseline < eq.height as i32);
    assert!(eq.height > render("E=mc^2", false).unwrap().height);
    assert!(render(r"\begin{aligned}a&=b\\c&=d\end{aligned}", true).is_ok());
}
