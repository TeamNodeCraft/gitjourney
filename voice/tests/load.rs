//! (needs the model: KOKORO_DIR with model_quantized.onnx in it; skipped without)

#[test]
fn reads_the_model() {
    let Ok(dir) = std::env::var("KOKORO_DIR") else { return };
    let bytes = std::fs::read(format!("{dir}/model_quantized.onnx")).unwrap();
    let t = std::time::Instant::now();
    let m = gitjourney_voice::onnx::Model::parse(&bytes).unwrap();
    eprintln!("{} nodes, {} initializers in {:?}", m.nodes.len(), m.inits.len(), t.elapsed());
    let c = m.node("/decoder/decoder/generator/conv_post/Conv").unwrap();
    let w = m.init(&c.inputs[1]).unwrap();
    assert_eq!(w.dims, vec![22, 128, 7]);
    assert_eq!(c.ints("pads"), vec![3, 3]);
}
