//! Editable 2D poses. OpenPose index mappings are data, not inference code.
use serde::{Deserialize, Serialize};
use vectorcraft_geom::{Affine, Point};
pub mod json;

pub const COCO: [usize; 18] = [0, 1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18];
pub const BODY_EDGES: [(usize, usize); 24] = [
    (1, 8),
    (1, 2),
    (2, 3),
    (3, 4),
    (1, 5),
    (5, 6),
    (6, 7),
    (8, 9),
    (9, 10),
    (10, 11),
    (8, 12),
    (12, 13),
    (13, 14),
    (1, 0),
    (0, 15),
    (15, 17),
    (0, 16),
    (16, 18),
    (14, 19),
    (19, 20),
    (14, 21),
    (11, 22),
    (22, 23),
    (11, 24),
];
pub const BODY_NAMES: [&str; 25] = [
    "Nose",
    "Neck",
    "RShoulder",
    "RElbow",
    "RWrist",
    "LShoulder",
    "LElbow",
    "LWrist",
    "MidHip",
    "RHip",
    "RKnee",
    "RAnkle",
    "LHip",
    "LKnee",
    "LAnkle",
    "REye",
    "LEye",
    "REar",
    "LEar",
    "LBigToe",
    "LSmallToe",
    "LHeel",
    "RBigToe",
    "RSmallToe",
    "RHeel",
];
pub const COLORS: [[u8; 3]; 18] = [
    [255, 0, 0],
    [255, 85, 0],
    [255, 170, 0],
    [255, 255, 0],
    [170, 255, 0],
    [85, 255, 0],
    [0, 255, 0],
    [0, 255, 85],
    [0, 255, 170],
    [0, 255, 255],
    [0, 170, 255],
    [0, 85, 255],
    [0, 0, 255],
    [85, 0, 255],
    [170, 0, 255],
    [255, 0, 255],
    [255, 0, 170],
    [255, 0, 85],
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Schema {
    #[default]
    #[serde(rename = "COCO-18")]
    Coco18,
    #[serde(rename = "BODY_25")]
    Body25,
}
impl Schema {
    pub fn name(self) -> &'static str {
        match self {
            Self::Coco18 => "COCO-18",
            Self::Body25 => "BODY_25",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Joint {
    pub p: Point,
    pub confidence: f32,
    pub enabled: bool,
    #[serde(default)]
    pub inferred: bool,
}
impl Joint {
    fn at(x: f64, y: f64) -> Self {
        Self { p: Point::new(x, y), confidence: 1.0, enabled: true, inferred: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parts {
    pub body: bool,
    pub face: bool,
    pub left_hand: bool,
    pub right_hand: bool,
    pub feet: bool,
}
impl Default for Parts {
    fn default() -> Self {
        Self { body: true, face: false, left_hand: false, right_hand: false, feet: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pose {
    pub schema: Schema,
    pub parts: Parts,
    pub body: Vec<Joint>,
    pub face: Vec<Joint>,
    pub left_hand: Vec<Joint>,
    pub right_hand: Vec<Joint>,
    pub frame: Affine,
    pub line_width: f64,
    pub joint_radius: f64,
    pub threshold: f32,
    pub labels: bool,
}
impl Pose {
    /// Anatomical forward-kinematics parent. MidHip is the body root even in COCO mode.
    pub fn parent(&self, part: usize, index: usize) -> Option<(usize, usize)> {
        if self.joints(part)?.get(index).is_none() {
            return None;
        }
        let root = if self.body.get(8).is_some_and(|j| j.confidence > 0.) { 8 } else { 1 };
        match part {
            0 => {
                if index == root {
                    return None;
                }
                let parents = [1, 8, 1, 2, 3, 1, 5, 6, 8, 8, 9, 10, 8, 12, 13, 0, 0, 15, 16, 14, 19, 14, 11, 22, 11];
                let parent = *parents.get(index)?;
                Some((0, if parent == 8 { root } else { parent }))
            }
            1 => Some((0, 0)),
            2 | 3 if index == 0 => Some((0, if part == 2 { 7 } else { 4 })),
            2 | 3 => Some((part, if (index - 1) % 4 == 0 { 0 } else { index - 1 })),
            _ => None,
        }
    }
    pub fn descendant(&self, joint: (usize, usize), ancestor: (usize, usize)) -> bool {
        let mut at = Some(joint);
        for _ in 0..140 {
            let Some(joint) = at else {
                return false;
            };
            if joint == ancestor {
                return true;
            }
            at = self.parent(joint.0, joint.1);
        }
        false
    }
    pub fn edit_visible(&self, part: usize, index: usize) -> bool {
        self.visible(part, index) || (part == 0 && index == 8 && self.parts.body && self.body.get(8).is_some_and(|j| j.enabled && j.confidence > 0.))
    }
    /// Apply one gesture to disjoint selected branches in document coordinates.
    pub fn gesture(&mut self, selected: &[(usize, usize)], mode: &str, delta: vectorcraft_geom::Vec2) -> Result<(), String> {
        self.validate()?;
        if !matches!(mode, "rotate" | "translate" | "axial") || !delta.is_finite() || self.frame.determinant().abs() < 1e-12 {
            return Err("invalid Pose gesture or singular transform".into());
        }
        for &(part, index) in selected {
            if self.joints(part).and_then(|j| j.get(index)).is_none() {
                return Err("missing Pose joint".into());
            }
        }
        let original = self.clone();
        let inverse = self.frame.inverse();
        for &joint in selected {
            if selected.iter().any(|other| *other != joint && original.descendant(joint, *other)) {
                continue;
            }
            let current = original.joints(joint.0).and_then(|j| j.get(joint.1)).ok_or("missing Pose joint")?;
            let at = original.frame * current.p;
            let parent = original
                .parent(joint.0, joint.1)
                .and_then(|(part, index)| original.joints(part).and_then(|j| j.get(index)))
                .map(|j| original.frame * j.p);
            let transform = if mode == "translate" || parent.is_none() {
                Affine::translate(delta)
            } else {
                let parent = parent.ok_or("missing parent")?;
                let bone = at - parent;
                let length = bone.hypot();
                if length < 1e-9 {
                    Affine::IDENTITY
                } else if mode == "axial" {
                    let direction = bone / length;
                    let amount = delta.dot(direction).max(0.1 - length);
                    Affine::translate(direction * amount)
                } else {
                    let target = bone + delta;
                    if target.hypot() < 1e-9 {
                        Affine::IDENTITY
                    } else {
                        Affine::translate(parent.to_vec2())
                            * Affine::rotate(target.y.atan2(target.x) - bone.y.atan2(bone.x))
                            * Affine::translate(-parent.to_vec2())
                    }
                }
            };
            for part in 0..4 {
                let indices: Vec<_> =
                    original.joints(part).into_iter().flat_map(|j| 0..j.len()).filter(|index| original.descendant((part, *index), joint)).collect();
                for index in indices {
                    if let Some(value) = self.joints_mut(part).and_then(|j| j.get_mut(index)) {
                        let old = original.joints(part).and_then(|j| j.get(index)).ok_or("missing joint")?;
                        value.p = inverse * (transform * (original.frame * old.p));
                    }
                }
            }
        }
        self.validate()
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.body.len() != 25
            || !matches!(self.face.len(), 68 | 70)
            || self.left_hand.len() != 21
            || self.right_hand.len() != 21
            || !self.frame.as_coeffs().iter().all(|v| v.is_finite() && v.abs() <= 1e100)
            || !self.line_width.is_finite()
            || !(0.000001..=1e100).contains(&self.line_width)
            || !self.joint_radius.is_finite()
            || !(0.000001..=1e100).contains(&self.joint_radius)
            || !self.threshold.is_finite()
            || !(0.0..=1.0).contains(&self.threshold)
            || self.body.iter().chain(&self.face).chain(&self.left_hand).chain(&self.right_hand).any(|j| {
                !j.p.is_finite() || j.p.x.abs() > 1e100 || j.p.y.abs() > 1e100 || !j.confidence.is_finite() || !(0.0..=1.0).contains(&j.confidence)
            })
        {
            return Err("invalid Pose data".into());
        }
        Ok(())
    }
    pub fn joints(&self, part: usize) -> Option<&[Joint]> {
        Some(match part {
            0 => &self.body,
            1 => &self.face,
            2 => &self.left_hand,
            3 => &self.right_hand,
            _ => return None,
        })
    }
    pub fn joints_mut(&mut self, part: usize) -> Option<&mut [Joint]> {
        Some(match part {
            0 => &mut self.body,
            1 => &mut self.face,
            2 => &mut self.left_hand,
            3 => &mut self.right_hand,
            _ => return None,
        })
    }
    pub fn visible(&self, part: usize, index: usize) -> bool {
        let active = match part {
            0 => self.parts.body && (self.schema == Schema::Body25 || COCO.contains(&index)) && (index < 19 || self.parts.feet),
            1 => self.parts.face,
            2 => self.parts.left_hand,
            3 => self.parts.right_hand,
            _ => false,
        };
        active && self.joints(part).and_then(|j| j.get(index)).is_some_and(|j| j.enabled && j.confidence > 0.0 && j.confidence >= self.threshold)
    }
    pub fn template(center: Point) -> Self {
        let xy = [
            (0., -140.),
            (0., -100.),
            (-45., -95.),
            (-65., -25.),
            (-80., 40.),
            (45., -95.),
            (65., -25.),
            (80., 40.),
            (0., 30.),
            (-30., 30.),
            (-35., 110.),
            (-40., 190.),
            (30., 30.),
            (35., 110.),
            (40., 190.),
            (-10., -148.),
            (10., -148.),
            (-22., -140.),
            (22., -140.),
            (55., 198.),
            (62., 196.),
            (32., 192.),
            (-55., 198.),
            (-62., 196.),
            (-32., 192.),
        ];
        let body = xy.into_iter().map(|(x, y)| Joint::at(x, y)).collect();
        // Standard neutral schematic face, in conventional 68-landmark groups plus pupils.
        let mut face = vec![Joint::at(0., -140.); 70];
        for (start, count, cx, cy, rx, ry, from, to) in [
            (0, 17, 0., -147., 25., 30., 0., std::f64::consts::PI),
            (17, 5, -12., -155., 10., 4., std::f64::consts::PI, 2. * std::f64::consts::PI),
            (22, 5, 12., -155., 10., 4., std::f64::consts::PI, 2. * std::f64::consts::PI),
            (31, 5, 0., -137., 8., 4., 0., std::f64::consts::PI),
            (36, 6, -11., -148., 7., 3., 0., 2. * std::f64::consts::PI),
            (42, 6, 11., -148., 7., 3., 0., 2. * std::f64::consts::PI),
            (48, 12, 0., -126., 12., 5., 0., 2. * std::f64::consts::PI),
            (60, 8, 0., -126., 7., 2., 0., 2. * std::f64::consts::PI),
        ] {
            for i in 0..count {
                let angle = from + (to - from) * i as f64 / if start < 36 { (count - 1) as f64 } else { count as f64 };
                face[start + i] = Joint::at(cx + rx * angle.cos(), cy + ry * angle.sin());
            }
        }
        for i in 0..4 {
            face[27 + i] = Joint::at(0., -150. + i as f64 * 4.);
        }
        face[68] = Joint::at(-11., -148.);
        face[69] = Joint::at(11., -148.);
        let hand = |side: f64| {
            let mut out = vec![Joint::at(side * 80., 40.)];
            for finger in 0..5 {
                for joint in 1..=4 {
                    out.push(Joint::at(
                        side * (80. + (finger as f64 - 2.) * 4. + joint as f64 * (finger as f64 - 2.) * 0.9),
                        40. + joint as f64 * (if finger == 0 { 5. } else { 8. }),
                    ));
                }
            }
            out
        };
        Self {
            schema: Schema::Coco18,
            parts: Parts::default(),
            body,
            face,
            left_hand: hand(1.),
            right_hand: hand(-1.),
            frame: Affine::translate(center.to_vec2()),
            line_width: 3.,
            joint_radius: 4.,
            threshold: 0.,
            labels: false,
        }
    }
    pub fn mirror(&mut self) {
        let (min, max) = self.body.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), j| (a.min(j.p.x), b.max(j.p.x)));
        for part in 0..4 {
            if let Some(joints) = self.joints_mut(part) {
                for j in joints {
                    j.p.x = min + max - j.p.x;
                }
            }
        }
        for (a, b) in [(2, 5), (3, 6), (4, 7), (9, 12), (10, 13), (11, 14), (15, 16), (17, 18), (19, 22), (20, 23), (21, 24)] {
            self.body.swap(a, b);
        }
        std::mem::swap(&mut self.left_hand, &mut self.right_hand);
        for (a, b) in [
            (0, 16),
            (1, 15),
            (2, 14),
            (3, 13),
            (4, 12),
            (5, 11),
            (6, 10),
            (7, 9),
            (17, 26),
            (18, 25),
            (19, 24),
            (20, 23),
            (21, 22),
            (31, 35),
            (32, 34),
            (36, 45),
            (37, 44),
            (38, 43),
            (39, 42),
            (40, 47),
            (41, 46),
            (48, 54),
            (49, 53),
            (50, 52),
            (55, 59),
            (56, 58),
            (60, 64),
            (61, 63),
            (65, 67),
            (68, 69),
        ] {
            if b < self.face.len() {
                self.face.swap(a, b);
            }
        }
    }
}

pub fn owner(doc: &crate::Document, id: crate::NodeId) -> Option<crate::NodeId> {
    let mut at = Some(id);
    while let Some(id) = at {
        if doc.node(id)?.extras().pose.is_some() {
            return Some(id);
        }
        at = doc.parent_of(id);
    }
    None
}

pub fn connections(pose: &Pose) -> Vec<(usize, usize, usize)> {
    let mut out = vec![];
    for (a, b) in BODY_EDGES {
        if pose.schema == Schema::Coco18 && a == 8 {
            continue;
        }
        out.push((0, a, b));
    }
    if pose.schema == Schema::Coco18 {
        out.extend([(0, 1, 9), (0, 1, 12)]);
    }
    for part in [2, 3] {
        for finger in 0..5 {
            let root = 1 + finger * 4;
            out.push((part, 0, root));
            for i in root..root + 3 {
                out.push((part, i, i + 1));
            }
        }
    }
    for (start, end, closed) in [
        (0, 16, false),
        (17, 21, false),
        (22, 26, false),
        (27, 30, false),
        (31, 35, false),
        (36, 41, true),
        (42, 47, true),
        (48, 59, true),
        (60, 67, true),
    ] {
        for i in start..end {
            out.push((1, i, i + 1));
        }
        if closed {
            out.push((1, end, start));
        }
    }
    out
}
