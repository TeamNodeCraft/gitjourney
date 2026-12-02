//! (a look at how each kind of layer is laid out in the ONNX; needs KOKORO_DIR)
#[test]
fn probe() {
    let Ok(dir) = std::env::var("KOKORO_DIR") else { return };
    let Ok(pat) = std::env::var("PROBE") else { return };
    let m = gitjourney_voice::onnx::Model::parse(&std::fs::read(format!("{dir}/model_quantized.onnx")).unwrap()).unwrap();
    for n in m.nodes.iter().filter(|n| n.name.contains(&pat)) {
        let ins: Vec<String> = n.inputs.iter().map(|i| match m.inits.get(i) {
            Some(t) => { let v = t.f32s(); format!("#{}{:?}={:?}", i.rsplit(['/', '.']).next().unwrap_or(""), t.dims, &v[..v.len().min(3)]) }
            None => i.rsplit('/').next().unwrap_or(i).to_string(),
        }).collect();
        let attrs: Vec<String> = n.attrs.iter().map(|(k, a)| format!("{k}={}{}{:?}", a.i, if a.f != 0.0 { format!("f{}", a.f) } else { String::new() }, a.ints)).collect();
        println!("{:22} {:40} {:?} -> {:?} {:?}", n.op, n.name.rsplit('/').take(2).collect::<Vec<_>>().join("<"), ins, n.outputs.iter().map(|o| o.rsplit('/').next().unwrap_or(o)).collect::<Vec<_>>(), attrs);
    }
}
