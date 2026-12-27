use javdb_desktop::cards::*;
fn main() {
    // download a real cover image first using curl
    let cover_path = std::env::temp_dir().join("javdb_card_cover_test.jpg");
    let _ = std::process::Command::new(r"C:\Windows\System32\curl.exe")
        .args([
            "-sSL",
            "--max-time",
            "25",
            "-o",
            cover_path.to_str().unwrap(),
            "https://c0.jdbstatic.com/covers/z4/z4m14b.jpg",
        ])
        .output();
    let cover = image::open(&cover_path).ok().map(|i| i.to_rgba8());
    std::fs::create_dir_all("previews/cards").unwrap();
    for t in THEMES {
        let input = ReviewCardInput {
            code: "START-689",
            title: "結婚前に身につけたい痴女SEXマナー講座 中文字幕测试标题展示",
            score: 5,
            author: "iamerdiofc",
            content: "老师的作品一如既往地稳！剧情虽然套路但演绎非常投入，开头的互动环节气氛拉满。中文字幕组这次的翻译也很接地气，值得四刷收藏！\n\n# 个人年度最佳候选之一",
            date: "2026-12-26",
            theme_id: t.id,
            cover: cover.as_ref(),
        };
        let img = render_review_card(&input).unwrap();
        let out = format!("previews/cards/review_{}.png", t.id);
        img.save(&out).unwrap();
        println!("saved {out}");
    }
    let d = AnnualReportData {
        year: 2026,
        total_movies_indexed: 1280,
        total_magnets_indexed: 7460,
        total_reviews: 632,
        total_downloaded: 86,
        avg_score: 4.28,
        top_tags: vec![
            ("中字".into(), 420),
            ("劇情".into(), 360),
            ("單體作品".into(), 290),
            ("4K".into(), 210),
            ("美少女電影".into(), 180),
            ("苗條".into(), 150),
            ("素人作品".into(), 130),
            ("中出".into(), 110),
        ],
        top_codes: Vec::new(),
    };
    let img = render_annual_report(&d, "midnight").unwrap();
    img.save("previews/cards/annual_report.png").unwrap();
    println!("saved annual report {:?}", img.dimensions());
}
