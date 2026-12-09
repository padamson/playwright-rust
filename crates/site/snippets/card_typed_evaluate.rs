// Any Serialize value goes in; your own type comes out.
#[derive(serde::Deserialize)]
struct Size { width: f64, height: f64 }

let size: Size = page
    .evaluate(
        "([sel, pad]) => { const r = document.querySelector(sel)
            .getBoundingClientRect(); return { width: r.width + pad, height: r.height + pad }; }",
        ("h1", 8),
    )
    .await?;
