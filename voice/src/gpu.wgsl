// Kokoro's vocoder's kernels: each the same five bindings (its numbers, an input, weights, a third
// input, the output), any it doesn't need bound to a stand-in.

struct P {
    a: u32,
    b: u32,
    c: u32,
    d: u32,
    e: u32,
    f: u32,
    g: u32,
    h: u32,
    fa: f32,
    fb: f32,
    fc: f32,
    fd: f32,
};

@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> x: array<f32>;
@group(0) @binding(2) var<storage, read> w: array<f32>;
@group(0) @binding(3) var<storage, read> z: array<f32>;
@group(0) @binding(4) var<storage, read_write> o: array<f32>;

// a 1-D convolution: p.a in channels, p.b out, p.c length in, p.d length out, p.e kernel, p.f stride,
// p.g dilation, p.h padding on the left; w [out][in][k], z the bias; p.fa the first output step
// this dispatch makes (a big one is made a stretch of time at a time). Each invocation four outputs
// along time for four output channels: each input read once for four channels, each weight once
// for four times.
@compute @workgroup_size(64)
fn conv(@builtin(global_invocation_id) id: vec3<u32>) {
    let t0 = id.x * 4u + u32(p.fa);
    let co0 = id.y * 4u;
    if (t0 >= p.d || co0 >= p.b) {
        return;
    }
    let last = p.b - 1u;
    let c1 = min(co0 + 1u, last);
    let c2 = min(co0 + 2u, last);
    let c3 = min(co0 + 3u, last);
    var a0 = vec4<f32>(z[co0]);
    var a1 = vec4<f32>(z[c1]);
    var a2 = vec4<f32>(z[c2]);
    var a3 = vec4<f32>(z[c3]);
    let tin = i32(p.c);
    let base = i32(t0 * p.f) - i32(p.h);
    let st = i32(p.f);
    let wrow = p.a * p.e;
    for (var ci = 0u; ci < p.a; ci++) {
        let wb = ci * p.e;
        let xb = i32(ci * p.c);
        for (var k = 0u; k < p.e; k++) {
            let ti = base + i32(k * p.g);
            let t1 = ti + st;
            let t2 = ti + 2 * st;
            let t3 = ti + 3 * st;
            var v = vec4<f32>(0.0);
            if (ti >= 0 && ti < tin) { v.x = x[xb + ti]; }
            if (t1 >= 0 && t1 < tin) { v.y = x[xb + t1]; }
            if (t2 >= 0 && t2 < tin) { v.z = x[xb + t2]; }
            if (t3 >= 0 && t3 < tin) { v.w = x[xb + t3]; }
            let wk = wb + k;
            a0 += w[co0 * wrow + wk] * v;
            a1 += w[c1 * wrow + wk] * v;
            a2 += w[c2 * wrow + wk] * v;
            a3 += w[c3 * wrow + wk] * v;
        }
    }
    let n = min(4u, p.d - t0);
    for (var j = 0u; j < 4u; j++) {
        let co = co0 + j;
        if (co > last) {
            break;
        }
        var a = a0;
        if (j == 1u) { a = a1; } else if (j == 2u) { a = a2; } else if (j == 3u) { a = a3; }
        let ob = co * p.d + t0;
        o[ob] = a.x;
        if (n > 1u) { o[ob + 1u] = a.y; }
        if (n > 2u) { o[ob + 2u] = a.z; }
        if (n > 3u) { o[ob + 3u] = a.w; }
    }
}

// a transposed 1-D convolution: p.a in, p.b out, p.c length in, p.d length out, p.e kernel, p.f
// stride, p.g groups (0: one), p.h padding; w [in][out / groups][k], z the bias; p.fa the first
// output step this dispatch makes
@compute @workgroup_size(64)
fn conv_t(@builtin(global_invocation_id) id: vec3<u32>) {
    let t = id.x + u32(p.fa);
    let co = id.y;
    if (t >= p.d || co >= p.b) {
        return;
    }
    let groups = max(p.g, 1u);
    let cout_g = p.b / groups;
    let cin_g = p.a / groups;
    let g = co / cout_g;
    let oc = co - g * cout_g;
    var acc = z[co];
    let tp = i32(t + p.h);
    for (var k = 0u; k < p.e; k++) {
        let num = tp - i32(k);
        if (num < 0 || num % i32(p.f) != 0) {
            continue;
        }
        let ti = u32(num / i32(p.f));
        if (ti >= p.c) {
            continue;
        }
        for (var ci = g * cin_g; ci < (g + 1u) * cin_g; ci++) {
            acc += x[ci * p.c + ti] * w[(ci * cout_g + oc) * p.e + k];
        }
    }
    o[co * p.d + t] = acc;
}

// nearest-neighbour upsampling by two: x [p.a][p.b] -> o [p.a][2 p.b]
@compute @workgroup_size(256)
fn up2(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = 2u * p.b;
    let i = id.x + id.y * 65535u * 256u;
    if (i >= p.a * n) {
        return;
    }
    let r = i / n;
    let j = i % n;
    o[i] = x[r * p.b + j / 2u];
}

// each row's mean and 1/sqrt(variance + 1e-5): p.a its length; o [rows][2]
var<workgroup> s1: array<f32, 256>;
var<workgroup> s2: array<f32, 256>;
@compute @workgroup_size(256)
fn stats(@builtin(local_invocation_id) l: vec3<u32>, @builtin(workgroup_id) g: vec3<u32>) {
    let r = g.x;
    let n = p.a;
    var a = 0.0;
    var b = 0.0;
    for (var i = l.x; i < n; i += 256u) {
        let v = x[r * n + i];
        a += v;
        b += v * v;
    }
    s1[l.x] = a;
    s2[l.x] = b;
    workgroupBarrier();
    for (var s = 128u; s > 0u; s >>= 1u) {
        if (l.x < s) {
            s1[l.x] += s1[l.x + s];
            s2[l.x] += s2[l.x + s];
        }
        workgroupBarrier();
    }
    if (l.x == 0u) {
        let m = s1[0] / f32(n);
        let v = max(s2[0] / f32(n) - m * m, 0.0);
        o[r * 2u] = m;
        o[r * 2u + 1u] = 1.0 / sqrt(v + 1e-5);
    }
}

// AdaIN (with the stats w, and z: 1 + gamma, beta, alpha, each [rows]), then (p.c 1) Snake:
// p.a rows, p.b length
@compute @workgroup_size(256)
fn adain(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x + id.y * 65535u * 256u;
    if (i >= p.a * p.b) {
        return;
    }
    let r = i / p.b;
    var y = z[r] * (x[i] - w[r * 2u]) * w[r * 2u + 1u] + z[p.a + r];
    if (p.c == 1u) {
        let al = z[2u * p.a + r];
        let s = sin(al * y);
        y = y + s * s / al;
    }
    o[i] = y;
}

// o = p.fa x + p.fb o (p.a elements)
@compute @workgroup_size(256)
fn axpby(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x + id.y * 65535u * 256u;
    if (i >= p.a) {
        return;
    }
    var v = p.fb * o[i];
    if (p.fa != 0.0) {
        v += p.fa * x[i];
    }
    o[i] = v;
}

// o = leaky_relu(o, p.fa) (p.a elements)
@compute @workgroup_size(256)
fn leaky(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x + id.y * 65535u * 256u;
    if (i >= p.a) {
        return;
    }
    let v = o[i];
    o[i] = select(v * p.fa, v, v >= 0.0);
}

// reflection pad of one on the left: x [p.a][p.b] -> o [p.a][p.b + 1]
@compute @workgroup_size(256)
fn pad1(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = p.b + 1u;
    let i = id.x + id.y * 65535u * 256u;
    if (i >= p.a * n) {
        return;
    }
    let r = i / n;
    let j = i % n;
    o[i] = select(x[r * p.b + j - 1u], x[r * p.b + 1u], j == 0u);
}
