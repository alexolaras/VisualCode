//! Draws a scope from `fixtures/layout` as SVG, to judge a layout by eye.
//!
//! cargo run --release -p plat-layout --example draw fixtures/layout/024-TTDDialog.json > scope.svg

#![allow(clippy::print_stdout, clippy::unwrap_used)]

use plat_layout::{Size, seed};
use serde_json::Value;

fn main() {
    let path = std::env::args().nth(1).expect("usage: draw FIXTURE");
    let scope: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let number = |value: &Value| value.as_u64().unwrap() as usize;
    let blocks = scope["blocks"].as_array().unwrap();
    let size = |block: &Value| Size {
        width: number(&block["width"]) as i32,
        height: number(&block["height"]) as i32,
    };
    let sizes: Vec<Size> = blocks.iter().map(size).collect();
    let wires: Vec<_> =
        scope["wires"].as_array().unwrap().iter().map(|w| (number(&w[0]), number(&w[1]))).collect();
    let layout = seed(&sizes, &wires);

    let Size { width, height } = layout.size;
    println!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='-20 -20 {} {}'>",
        width + 40,
        height + 40
    );
    println!(
        "<rect x='-20' y='-20' width='100%' height='100%' fill='#fff'/><g fill='none' stroke-width='1.5'>"
    );
    for &(from, to) in &wires {
        let (a, b) = (layout.positions[from], layout.positions[to]);
        let (y1, y2) = (a.y + sizes[from].height / 2, b.y + sizes[to].height / 2);
        let backward = layout.backward.contains(&(from, to));
        let (x1, x2) =
            if backward { (a.x, b.x + sizes[to].width) } else { (a.x + sizes[from].width, b.x) };
        let bend = (x2 - x1) / 2;
        let color = if backward { "#d55e00" } else { "#7a8ba6" };
        println!(
            "<path stroke='{color}' d='M{x1} {y1}C{} {y1} {} {y2} {x2} {y2}'/>",
            x1 + bend,
            x2 - bend
        );
    }
    println!("</g><g font-family='sans-serif' font-size='15'>");
    for (block, (at, size)) in blocks.iter().zip(layout.positions.iter().zip(&sizes)) {
        println!(
            "<rect x='{}' y='{}' width='{}' height='{}' rx='4' fill='#eef3fb' stroke='#33507a'/>",
            at.x, at.y, size.width, size.height
        );
        let name: String = block["name"]
            .as_str()
            .unwrap()
            .chars()
            .filter(|c| !"<>&".contains(*c))
            .take(21)
            .collect();
        println!("<text x='{}' y='{}'>{name}</text>", at.x + 8, at.y + 22);
    }
    println!("</g></svg>");
}
