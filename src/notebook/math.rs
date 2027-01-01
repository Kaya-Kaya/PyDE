//! Typeset restricted math boxes with Tectonic's in-memory XeTeX pass.
mod font;
mod xdv;
use anyhow::{Context, Result, ensure};
use std::{cell::RefCell, rc::Rc};
use tectonic::{
    config::PersistentConfig,
    driver::{OutputFormat, PassSetting, ProcessingSessionBuilder},
    io::{DigestData, InputHandle, IoProvider, OpenResult},
    status::{NoopStatusBackend, StatusBackend},
};
use tectonic_bundles::Bundle;

// Each session takes ownership of its bundle. Keep the parsed index on the
// equation worker and share it with both XeTeX and the font reader.
#[derive(Clone)]
struct Resources(Rc<RefCell<Box<dyn Bundle>>>);

impl Resources {
    fn open() -> Result<Self> {
        Ok(Self(Rc::new(RefCell::new(
            PersistentConfig::default().default_bundle(false)?,
        ))))
    }
}

impl IoProvider for Resources {
    fn input_open_name(
        &mut self,
        name: &str,
        status: &mut dyn StatusBackend,
    ) -> OpenResult<InputHandle> {
        self.0.borrow_mut().input_open_name(name, status)
    }
}

impl Bundle for Resources {
    fn get_digest(&mut self) -> Result<DigestData> {
        self.0.borrow_mut().get_digest()
    }

    fn all_files(&self) -> Vec<String> {
        self.0.borrow().all_files()
    }
}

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

type Job = (
    Vec<(String, bool)>,
    smol::channel::Sender<Vec<Option<Equation>>>,
);

// The bundle isn't Send, so keep it on one thread across notebook redraws.
#[derive(Clone)]
pub(crate) struct Worker(smol::channel::Sender<Job>);

impl Default for Worker {
    fn default() -> Self {
        let (tx, rx) = smol::channel::bounded::<Job>(1);
        std::thread::spawn(move || {
            // Load the index while GPUI is still discovering visible cells.
            let mut resources = std::panic::catch_unwind(|| {
                let mut bundle = Resources::open()?;
                bundle
                    .input_open_name("article.cls", &mut NoopStatusBackend::default())
                    .must_exist()?;
                Ok::<_, anyhow::Error>(bundle)
            })
            .ok()
            .and_then(Result::ok);
            while let Ok((batch, reply)) = rx.recv_blocking() {
                let inputs: Vec<_> = batch
                    .iter()
                    .map(|(tex, display)| (tex.as_str(), *display))
                    .collect();
                if resources.is_none() {
                    resources = std::panic::catch_unwind(Resources::open)
                        .ok()
                        .and_then(Result::ok);
                }
                if let Some(bundle) = &resources {
                    let _ = reply.try_send(render(bundle, &inputs));
                }
            }
        });
        Self(tx)
    }
}

impl Worker {
    pub async fn render(&self, batch: Vec<(String, bool)>) -> Vec<Option<Equation>> {
        let count = batch.len();
        let (tx, rx) = smol::channel::bounded(1);
        let _ = self.0.send((batch, tx)).await;
        // GPUI's deterministic test scheduler disallows cross-thread wakes.
        #[cfg(test)]
        let result = rx.recv_blocking();
        #[cfg(not(test))]
        let result = rx.recv().await;
        result.unwrap_or_else(|_| (0..count).map(|_| None).collect())
    }
}

fn render(resources: &Resources, formulas: &[(&str, bool)]) -> Vec<Option<Equation>> {
    if formulas.is_empty() {
        return Vec::new();
    }
    let Ok(result) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        layout(resources, formulas).and_then(|data| xdv::draw(resources.clone(), &data))
    })) else {
        return formulas.iter().map(|_| None).collect();
    };
    if let Ok(pages) = result
        && pages.len() == formulas.len()
    {
        return pages.into_iter().map(Some).collect();
    }
    // Isolate a bad expression without losing the rest of the batch.
    if formulas.len() == 1 {
        return vec![None];
    }
    let (left, right) = formulas.split_at(formulas.len() / 2);
    let mut pages = render(resources, left);
    pages.extend(render(resources, right));
    pages
}

fn rasterize(marks: Vec<Mark>, baseline: i32) -> Result<Equation> {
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

fn layout(resources: &Resources, formulas: &[(&str, bool)]) -> Result<Vec<u8>> {
    use std::fmt::Write;
    // XeLaTeX defaults to native OpenType text. Keep text inside math in
    // the same classic TeX font format as the symbols our XDV reader draws.
    let mut source = String::from(
        r"\documentclass{article}
\usepackage{amsmath,amssymb}
\renewcommand{\encodingdefault}{OT1}
\renewcommand{\rmdefault}{cmr}
\renewcommand{\sfdefault}{cmss}
\renewcommand{\ttdefault}{cmtt}
\begin{document}
\normalfont
",
    );
    for &(tex, display) in formulas {
        ensure!(supported(tex), "unsupported math source");
        let style = if display {
            r"\displaystyle"
        } else {
            r"\textstyle"
        };
        writeln!(
            source,
            r"\begingroup
\setbox0=\hbox{{${style} {tex}$}}
\shipout\hbox{{\special{{pyde:baseline}}\box0}}
\endgroup"
        )?;
    }
    source.push_str(r"\end{document}");
    let config = PersistentConfig::default();
    let root = tempfile::tempdir()?;
    let mut status = NoopStatusBackend::default();
    let mut builder = ProcessingSessionBuilder::default();
    builder
        .bundle(Box::new(resources.clone()))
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
    let resources = Resources::open().unwrap();
    let inputs = [
        (r"\frac{\alpha}{\mathbb{R}}+\sum_{i=1}^n i", true),
        ("E=mc^2", false),
        (r"\begin{aligned}a&=b\\c&=d\end{aligned}", true),
        (r"p_{\text{simple}} \sim p_{\text{data}}", false),
        (r"dX_t = u_t^{\text{ref}}(X_t|z)\,dt", true),
    ];
    let pages = xdv::draw(resources.clone(), &layout(&resources, &inputs).unwrap()).unwrap();
    assert_eq!(pages.len(), inputs.len());
    let eq = &pages[0];
    assert!(eq.alpha.contains(&255));
    assert!(eq.baseline > 0 && eq.baseline < eq.height as i32);
    assert!(eq.height > pages[1].height);
    for (page, input) in pages.iter().zip(inputs) {
        let single = render(&resources, &[input]).pop().unwrap().unwrap();
        assert_eq!(
            (page.width, page.height, page.baseline),
            (single.width, single.height, single.baseline)
        );
        assert!(page.alpha == single.alpha);
    }
    let mixed = render(&resources, &[inputs[0], (r"\frac{1}", false), inputs[1]]);
    assert_eq!(
        mixed.iter().map(Option::is_some).collect::<Vec<_>>(),
        [true, false, true]
    );
}
