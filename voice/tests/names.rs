#[test]
fn names() {
    let Ok(dir) = std::env::var("KOKORO_DIR") else { return };
    let Ok(pat) = std::env::var("NAMES") else { return };
    let m = gitjourney_voice::onnx::Model::parse(&std::fs::read(format!("{dir}/model_quantized.onnx")).unwrap()).unwrap();
    for n in m.nodes.iter().filter(|n| n.name.contains(&pat)) { println!("{} {}", n.op, n.name); }
}
