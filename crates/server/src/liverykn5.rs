//! Kunos `.kn5` car models, read for the livery editor (docs/livery-editor.md).
//!
//! A kn5 is little-endian: `sc6969`, a version (and one more u32 when the
//! version is above 5), the embedded textures (name + a whole DDS file each),
//! the materials (shader, properties, texture slots), then one tree of nodes.
//! A node is a transform (class 1, a row-major 4x4 matrix applied to row
//! vectors), a mesh (class 2: 44-byte vertices of position, normal, UV and
//! tangent, u16 triangle indices, its material) or a skinned mesh (class 3,
//! the driver: read past, not drawn).
//!
//! Checked on every car of one AC install (334 kn5): the Kunos cars and most mods
//! read to the last byte. Some mods ship an obfuscated kn5 whose texture
//! sizes are garbage; those fail here and the editor says the model is
//! protected. Nothing here decrypts anything.

use std::ops::Range;

/// A texture embedded in the kn5: its bytes are `bytes[range]`, a DDS file.
#[derive(Clone, Debug, PartialEq)]
pub struct Texture {
    pub name: String,
    pub range: Range<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Material {
    pub name: String,
    pub shader: String,
    /// (slot, texture name): ("txDiffuse", "Skin_00.dds").
    pub maps: Vec<(String, String)>,
    /// (name, first float): ("ksAmbient", 0.4), ("fresnelMaxLevel", 0.3)...
    pub props: Vec<(String, f32)>,
}

impl Material {
    pub fn diffuse(&self) -> Option<&str> {
        self.maps.iter().find(|(s, _)| s == "txDiffuse").map(|(_, t)| t.as_str())
    }
}

/// One drawable mesh, already moved into the car's space by its parents.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub name: String,
    pub material: usize,
    pub pos: Vec<[f32; 3]>,
    pub nrm: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub idx: Vec<u16>,
    /// Drawn from this distance on (0: from up close).
    pub lod_in: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub version: u32,
    pub textures: Vec<Texture>,
    pub materials: Vec<Material>,
    pub meshes: Vec<Mesh>,
}

impl Model {
    /// The texture a mesh is painted with, if any.
    pub fn diffuse_of(&self, m: &Mesh) -> Option<&str> {
        self.materials.get(m.material).and_then(Material::diffuse)
    }
}

pub const NOT_READABLE: &str = "This car's model could not be read (a protected or unusual kn5): the editor cannot show it.";

struct Cur<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.p.checked_add(n).filter(|&e| e <= self.b.len()).ok_or_else(|| format!("kn5 ends early at byte {}", self.p))?;
        let s = &self.b[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn str(&mut self) -> Result<String, String> {
        let n = self.u32()? as usize;
        if n > 4096 {
            return Err("kn5 name too long".into());
        }
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    /// A count of items at least `size` bytes each that must fit in what is left.
    fn count(&mut self, size: usize) -> Result<usize, String> {
        let n = self.u32()? as usize;
        if n.saturating_mul(size.max(1)) > self.b.len() - self.p {
            return Err(format!("kn5 count {n} does not fit at byte {}", self.p));
        }
        Ok(n)
    }
}

type Mat4 = [f32; 16];
const IDENTITY: Mat4 = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

/// a then b, row vectors: v * a * b.
fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut o = [0f32; 16];
    for r in 0..4 {
        for c in 0..4 {
            o[r * 4 + c] = (0..4).map(|k| a[r * 4 + k] * b[k * 4 + c]).sum();
        }
    }
    o
}

fn point(m: &Mat4, v: [f32; 3]) -> [f32; 3] {
    let f = |c: usize| v[0] * m[c] + v[1] * m[4 + c] + v[2] * m[8 + c] + m[12 + c];
    [f(0), f(1), f(2)]
}

fn dir(m: &Mat4, v: [f32; 3]) -> [f32; 3] {
    let f = |c: usize| v[0] * m[c] + v[1] * m[4 + c] + v[2] * m[8 + c];
    let o = [f(0), f(1), f(2)];
    let l = (o[0] * o[0] + o[1] * o[1] + o[2] * o[2]).sqrt();
    if l > 1e-9 { [o[0] / l, o[1] / l, o[2] / l] } else { o }
}

/// Read a whole kn5. `geometry: false` stops after the materials (enough to
/// list which textures a car uses).
pub fn parse(b: &[u8], geometry: bool) -> Result<Model, String> {
    if b.len() < 10 || &b[..6] != b"sc6969" {
        return Err("not a kn5".into());
    }
    let mut c = Cur { b, p: 6 };
    let version = c.u32()?;
    if version > 5 {
        c.u32()?;
    }
    let mut m = Model { version, ..Model::default() };
    for _ in 0..c.count(12)? {
        c.u32()?; // active
        let name = c.str()?;
        let n = c.u32()? as usize;
        let start = c.p;
        c.take(n)?;
        m.textures.push(Texture { name, range: start..start + n });
    }
    for _ in 0..c.count(18)? {
        let mut mat = Material { name: c.str()?, shader: c.str()?, maps: vec![], props: vec![] };
        c.take(2)?; // blend mode, alpha tested
        c.u32()?; // depth mode
        for _ in 0..c.count(44)? {
            let name = c.str()?;
            let v = c.f32()?;
            c.take(36)?; // then a vec2, vec3 and vec4
            mat.props.push((name, v));
        }
        for _ in 0..c.count(12)? {
            let slot = c.str()?;
            c.u32()?;
            let tex = c.str()?;
            mat.maps.push((slot, tex));
        }
        m.materials.push(mat);
    }
    if !geometry {
        return Ok(m);
    }
    node(&mut c, &IDENTITY, &mut m, 0)?;
    if c.p != b.len() {
        return Err(format!("kn5 has {} bytes after its nodes", b.len() - c.p));
    }
    Ok(m)
}

fn node(c: &mut Cur, parent: &Mat4, m: &mut Model, depth: usize) -> Result<(), String> {
    if depth > 64 {
        return Err("kn5 nodes nest too deep".into());
    }
    let class = c.u32()?;
    let name = c.str()?;
    let children = c.count(9)?;
    c.u8()?; // active
    let mut world = *parent;
    match class {
        1 => {
            let mut local = [0f32; 16];
            for v in &mut local {
                *v = c.f32()?;
            }
            world = mul(&local, parent);
        }
        2 => {
            c.take(3)?; // casts shadows, visible, transparent
            let nv = c.count(44)?;
            let mut mesh = Mesh { name, ..Mesh::default() };
            for _ in 0..nv {
                let mut f = [0f32; 11];
                for v in &mut f {
                    *v = c.f32()?;
                }
                mesh.pos.push(point(parent, [f[0], f[1], f[2]]));
                mesh.nrm.push(dir(parent, [f[3], f[4], f[5]]));
                mesh.uv.push([f[6], f[7]]);
            }
            let ni = c.count(2)?;
            let raw = c.take(ni * 2)?;
            mesh.idx = raw.chunks_exact(2).map(|x| u16::from_le_bytes([x[0], x[1]])).collect();
            mesh.material = c.u32()? as usize;
            c.u32()?; // layer
            mesh.lod_in = c.f32()?;
            c.f32()?; // lod out
            c.take(16)?; // bounding sphere
            let renderable = c.u8()? != 0;
            if mesh.idx.iter().any(|&i| i as usize >= nv) || mesh.material >= m.materials.len() {
                return Err(format!("kn5 mesh {} points outside itself", mesh.name));
            }
            if renderable && mesh.lod_in <= 0.0 && !mesh.idx.is_empty() {
                m.meshes.push(mesh);
            }
        }
        3 => {
            c.take(3)?;
            for _ in 0..c.count(68)? {
                c.str()?;
                c.take(64)?;
            }
            let nv = c.count(76)?;
            c.take(nv * 76)?;
            let ni = c.count(2)?;
            c.take(ni * 2)?;
            c.take(16)?; // material, layer, lod in, lod out
        }
        k => return Err(format!("kn5 node class {k}")),
    }
    for _ in 0..children {
        node(c, &world, m, depth + 1)?;
    }
    Ok(())
}

// ------------------------------------------------------------------ writing (tests)

/// A small kn5, for tests: one transform, one mesh per (material, texture),
/// each a unit quad offset along x. Its layout is the one `parse` reads.
#[cfg(test)]
pub fn sample(mats: &[(&str, &str)], textures: &[(&str, &[u8])]) -> Vec<u8> {
    fn s(o: &mut Vec<u8>, t: &str) {
        o.extend((t.len() as u32).to_le_bytes());
        o.extend(t.as_bytes());
    }
    let u = |o: &mut Vec<u8>, v: u32| o.extend(v.to_le_bytes());
    let f = |o: &mut Vec<u8>, v: f32| o.extend(v.to_le_bytes());
    let mut o = b"sc6969".to_vec();
    u(&mut o, 6);
    u(&mut o, 0);
    u(&mut o, textures.len() as u32);
    for (n, b) in textures {
        u(&mut o, 1);
        s(&mut o, n);
        u(&mut o, b.len() as u32);
        o.extend(*b);
    }
    u(&mut o, mats.len() as u32);
    for (name, tex) in mats {
        s(&mut o, name);
        s(&mut o, "ksPerPixel");
        o.extend([0, 0]);
        u(&mut o, 0);
        // "Skin_00.dds+Skin_00_MAP.dds+metal_detail.dds": a txDiffuse, then a
        // txMaps, then a txDetail (with useDetail = 1, detailUVMultiplier = 20)
        let mut t = tex.split('+');
        let (d, maps, detail) = (t.next().unwrap(), t.next(), t.next());
        let props: &[(&str, f32)] = if detail.is_some() { &[("ksDiffuse", 0.0), ("useDetail", 1.0), ("detailUVMultiplier", 20.0)] } else { &[("ksDiffuse", 0.0)] };
        u(&mut o, props.len() as u32);
        for (n, v) in props {
            s(&mut o, n);
            f(&mut o, *v);
            o.extend([0u8; 36]);
        }
        u(&mut o, 1 + u32::from(maps.is_some()) + u32::from(detail.is_some()));
        s(&mut o, "txDiffuse");
        u(&mut o, 0);
        s(&mut o, d);
        if let Some(mp) = maps {
            s(&mut o, "txMaps");
            u(&mut o, 1);
            s(&mut o, mp);
        }
        if let Some(dt) = detail {
            s(&mut o, "txDetail");
            u(&mut o, 2);
            s(&mut o, dt);
        }
    }
    // root: a transform moving everything up 1 m
    u(&mut o, 1);
    s(&mut o, "root");
    u(&mut o, mats.len() as u32);
    o.push(1);
    for v in [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 1., 0., 1.] {
        f(&mut o, v);
    }
    for (i, _) in mats.iter().enumerate() {
        u(&mut o, 2);
        s(&mut o, &format!("mesh{i}"));
        u(&mut o, 0);
        o.push(1);
        o.extend([1, 1, 0]);
        u(&mut o, 4);
        for (x, z, uu, vv) in [(0., 0., 0., 0.), (1., 0., 0.5, 0.), (1., 1., 0.5, 0.5), (0., 1., 0., 0.5)] {
            for v in [x + i as f32 * 2., 0., z, 0., 1., 0., uu, vv, 1., 0., 0.] {
                f(&mut o, v);
            }
        }
        u(&mut o, 6);
        for i in [0u16, 1, 2, 0, 2, 3] {
            o.extend(i.to_le_bytes());
        }
        u(&mut o, i as u32);
        u(&mut o, 0);
        f(&mut o, 0.);
        f(&mut o, 1000.);
        o.extend([0u8; 16]);
        o.push(1);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_textures_materials_and_moved_meshes() {
        let k = sample(&[("EXT_Carpaint", "Skin_00.dds"), ("EXT_Rim", "Rim.dds")], &[("Rim.dds", b"DDS 1234")]);
        let m = parse(&k, true).unwrap();
        assert_eq!(m.version, 6);
        assert_eq!(m.textures[0].name, "Rim.dds");
        assert_eq!(&k[m.textures[0].range.clone()], b"DDS 1234");
        assert_eq!(m.materials[0].diffuse(), Some("Skin_00.dds"));
        assert_eq!(m.meshes.len(), 2);
        // the root's translation (0, 1, 0) is applied
        assert_eq!(m.meshes[0].pos[2], [1., 1., 1.]);
        assert_eq!(m.meshes[1].pos[0], [2., 1., 0.]);
        assert_eq!(m.meshes[0].uv[2], [0.5, 0.5]);
        assert_eq!(m.diffuse_of(&m.meshes[1]), Some("Rim.dds"));
        assert_eq!(m.meshes[0].idx, vec![0, 1, 2, 0, 2, 3]);
    }

    #[test]
    fn materials_only_stops_early() {
        let k = sample(&[("a", "Skin_00.dds")], &[]);
        let m = parse(&k, false).unwrap();
        assert_eq!(m.materials.len(), 1);
        assert!(m.meshes.is_empty());
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        assert!(parse(b"hello world", true).is_err());
        let mut k = sample(&[("a", "Skin_00.dds")], &[]);
        k.push(0); // a stray byte after the nodes: not a model this reader understands
        assert!(parse(&k, true).is_err());
        let k = sample(&[("a", "Skin_00.dds")], &[]);
        assert!(parse(&k[..k.len() - 9], true).is_err());
        // a texture whose size runs past the end (what obfuscated mods look like)
        let mut k = sample(&[("a", "Skin_00.dds")], &[("t.dds", b"DDS ")]);
        let at = 6 + 4 + 4 + 4 + 4 + 4 + 5;
        k[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse(&k, true).is_err());
    }
}
