//! Just enough of ONNX's protobuf to read a model's graph: its nodes (what, named what, from and to
//! which tensors, with which attributes) and its initializers (the weights), by hand, without a
//! protobuf library.

use std::collections::HashMap;

/// A tensor stored in the model: its shape and values (int8 and uint8 weights kept as they are).
#[derive(Clone, Debug)]
pub struct Init {
    pub dims: Vec<usize>,
    pub data: Data,
}

#[derive(Clone, Debug)]
pub enum Data {
    F32(Vec<f32>),
    I8(Vec<i8>),
    U8(Vec<u8>),
    I64(Vec<i64>),
    I32(Vec<i32>),
}

impl Init {
    /// The values as floats (integers as they are, not dequantised).
    pub fn f32s(&self) -> Vec<f32> {
        match &self.data {
            Data::F32(v) => v.clone(),
            Data::I8(v) => v.iter().map(|&x| x as f32).collect(),
            Data::U8(v) => v.iter().map(|&x| x as f32).collect(),
            Data::I64(v) => v.iter().map(|&x| x as f32).collect(),
            Data::I32(v) => v.iter().map(|&x| x as f32).collect(),
        }
    }
    pub fn len(&self) -> usize {
        self.dims.iter().product::<usize>().max(1)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Clone, Debug, Default)]
pub struct Attr {
    pub f: f32,
    pub i: i64,
    pub s: Vec<u8>,
    pub ints: Vec<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub name: String,
    pub op: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub attrs: HashMap<String, Attr>,
}

impl Node {
    pub fn int(&self, k: &str, default: i64) -> i64 {
        self.attrs.get(k).map_or(default, |a| a.i)
    }
    pub fn ints(&self, k: &str) -> Vec<i64> {
        self.attrs.get(k).map(|a| a.ints.clone()).unwrap_or_default()
    }
    pub fn float(&self, k: &str, default: f32) -> f32 {
        self.attrs.get(k).map_or(default, |a| a.f)
    }
}

pub struct Model {
    pub nodes: Vec<Node>,
    pub inits: HashMap<String, Init>,
    /// (by node name)
    pub by_name: HashMap<String, usize>,
    /// (which node makes each tensor)
    pub producer: HashMap<String, usize>,
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Reader { b, p: 0 }
    }
    fn done(&self) -> bool {
        self.p >= self.b.len()
    }
    fn varint(&mut self) -> Result<u64, String> {
        let mut v = 0u64;
        let mut shift = 0;
        loop {
            let byte = *self.b.get(self.p).ok_or("truncated varint")?;
            self.p += 1;
            v |= ((byte & 0x7f) as u64) << shift;
            if byte & 0x80 == 0 {
                return Ok(v);
            }
            shift += 7;
            if shift > 63 {
                return Err("bad varint".into());
            }
        }
    }
    /// The next field: its number, wire type, and (length-delimited) its bytes or (varint) value.
    fn field(&mut self) -> Result<(u32, Field<'a>), String> {
        let key = self.varint()?;
        let (num, wt) = ((key >> 3) as u32, (key & 7) as u8);
        Ok((
            num,
            match wt {
                0 => Field::Varint(self.varint()?),
                1 => {
                    let v = u64::from_le_bytes(self.b.get(self.p..self.p + 8).ok_or("truncated")?.try_into().unwrap());
                    self.p += 8;
                    Field::Fixed64(v)
                }
                2 => {
                    let len = self.varint()? as usize;
                    let s = self.b.get(self.p..self.p + len).ok_or("truncated bytes")?;
                    self.p += len;
                    Field::Bytes(s)
                }
                5 => {
                    let v = u32::from_le_bytes(self.b.get(self.p..self.p + 4).ok_or("truncated")?.try_into().unwrap());
                    self.p += 4;
                    Field::Fixed32(v)
                }
                _ => return Err(format!("wire type {wt}")),
            },
        ))
    }
}

enum Field<'a> {
    Varint(u64),
    Fixed64(#[allow(dead_code)] u64),
    Bytes(&'a [u8]),
    Fixed32(u32),
}

fn string(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Packed or not: repeated varints.
fn varints(f: &Field, out: &mut Vec<i64>) -> Result<(), String> {
    match f {
        Field::Varint(v) => out.push(*v as i64),
        Field::Bytes(b) => {
            let mut r = Reader::new(b);
            while !r.done() {
                out.push(r.varint()? as i64);
            }
        }
        _ => {}
    }
    Ok(())
}

fn tensor(b: &[u8]) -> Result<(String, Init), String> {
    let mut r = Reader::new(b);
    let (mut dims, mut dt, mut name, mut raw): (Vec<i64>, i64, String, &[u8]) = (vec![], 0, String::new(), &[]);
    let (mut floats, mut i32s, mut i64s) = (Vec::new(), Vec::new(), Vec::new());
    while !r.done() {
        let (n, f) = r.field()?;
        match (n, &f) {
            (1, _) => varints(&f, &mut dims)?,
            (2, Field::Varint(v)) => dt = *v as i64,
            (4, Field::Bytes(b)) => floats.extend(b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap()))),
            (4, Field::Fixed32(v)) => floats.push(f32::from_bits(*v)),
            (5, _) => varints(&f, &mut i32s)?,
            (7, _) => varints(&f, &mut i64s)?,
            (8, Field::Bytes(b)) => name = string(b),
            (9, Field::Bytes(b)) => raw = b,
            _ => {}
        }
    }
    let dims: Vec<usize> = dims.iter().map(|&d| d as usize).collect();
    let data = match dt {
        1 => Data::F32(if raw.is_empty() { floats } else { raw.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() }),
        2 => Data::U8(if raw.is_empty() { i32s.iter().map(|&v| v as u8).collect() } else { raw.to_vec() }),
        3 => Data::I8(if raw.is_empty() { i32s.iter().map(|&v| v as i8).collect() } else { raw.iter().map(|&v| v as i8).collect() }),
        6 => Data::I32(if raw.is_empty() { i32s.iter().map(|&v| v as i32).collect() } else { raw.chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect() }),
        7 => Data::I64(if raw.is_empty() { i64s } else { raw.chunks_exact(8).map(|c| i64::from_le_bytes(c.try_into().unwrap())).collect() }),
        _ => Data::F32(vec![]),
    };
    Ok((name, Init { dims, data }))
}

fn attr(b: &[u8]) -> Result<(String, Attr), String> {
    let mut r = Reader::new(b);
    let mut a = Attr::default();
    let mut name = String::new();
    while !r.done() {
        let (n, f) = r.field()?;
        match (n, &f) {
            (1, Field::Bytes(b)) => name = string(b),
            (2, Field::Fixed32(v)) => a.f = f32::from_bits(*v),
            (3, Field::Varint(v)) => a.i = *v as i64,
            (4, Field::Bytes(b)) => a.s = b.to_vec(),
            (8, _) => varints(&f, &mut a.ints)?,
            _ => {}
        }
    }
    Ok((name, a))
}

fn node(b: &[u8]) -> Result<Node, String> {
    let mut r = Reader::new(b);
    let mut n = Node::default();
    while !r.done() {
        let (k, f) = r.field()?;
        if let Field::Bytes(b) = f {
            match k {
                1 => n.inputs.push(string(b)),
                2 => n.outputs.push(string(b)),
                3 => n.name = string(b),
                4 => n.op = string(b),
                5 => {
                    let (name, a) = attr(b)?;
                    n.attrs.insert(name, a);
                }
                _ => {}
            }
        }
    }
    Ok(n)
}

impl Model {
    pub fn parse(bytes: &[u8]) -> Result<Model, String> {
        let mut r = Reader::new(bytes);
        let mut graph: &[u8] = &[];
        while !r.done() {
            if let (7, Field::Bytes(b)) = r.field()? {
                graph = b;
            }
        }
        let mut g = Reader::new(graph);
        let (mut nodes, mut inits) = (Vec::new(), HashMap::new());
        while !g.done() {
            match g.field()? {
                (1, Field::Bytes(b)) => nodes.push(node(b)?),
                (5, Field::Bytes(b)) => {
                    let (name, t) = tensor(b)?;
                    inits.insert(name, t);
                }
                _ => {}
            }
        }
        let by_name = nodes.iter().enumerate().map(|(i, n)| (n.name.clone(), i)).collect();
        let producer = nodes.iter().enumerate().flat_map(|(i, n)| n.outputs.iter().map(move |o| (o.clone(), i))).collect();
        Ok(Model { nodes, inits, by_name, producer })
    }

    pub fn node(&self, name: &str) -> Result<&Node, String> {
        self.by_name.get(name).map(|&i| &self.nodes[i]).ok_or_else(|| format!("no node {name}"))
    }
    pub fn init(&self, name: &str) -> Result<&Init, String> {
        self.inits.get(name).ok_or_else(|| format!("no initializer {name}"))
    }
    /// The nodes whose name starts with `prefix` and whose op is `op`, in graph order.
    pub fn find(&self, prefix: &str, op: &str) -> Vec<&Node> {
        self.nodes.iter().filter(|n| n.op == op && n.name.starts_with(prefix)).collect()
    }
}
