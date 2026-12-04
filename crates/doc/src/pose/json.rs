use super::{COCO, Joint, Point, Pose, Schema};
use serde_json::{Value, json};

pub fn import(value: &Value) -> Result<Vec<Pose>, String> {
    let people = value
        .get("people")
        .and_then(Value::as_array)
        .filter(|p| !p.is_empty() && p.len() <= 64)
        .ok_or("expected OpenPose people array (1..64 people)")?;
    people
        .iter()
        .map(|person| {
            let mut pose = Pose::template(Point::ZERO);
            for part in 0..4 {
                if let Some(joints) = pose.joints_mut(part) {
                    for j in joints {
                        j.enabled = false;
                        j.confidence = 0.;
                        j.p = Point::ZERO;
                    }
                }
            }
            let read = |key: &str| -> Result<Vec<Joint>, String> {
                let Some(value) = person.get(key) else { return Ok(vec![]) };
                let flat = value.as_array().filter(|a| a.len() <= 210 && a.len() % 3 == 0).ok_or_else(|| format!("invalid {key}"))?;
                flat.as_chunks::<3>()
                    .0
                    .iter()
                    .map(|a| {
                        let x = a[0].as_f64().ok_or("invalid x")?;
                        let y = a[1].as_f64().ok_or("invalid y")?;
                        let c = a[2].as_f64().filter(|c| (0.0..=1.0).contains(c)).ok_or("invalid confidence")?;
                        Ok(Joint { p: Point::new(x, y), confidence: c as f32, enabled: c > 0., inferred: false })
                    })
                    .collect()
            };
            let body = read("pose_keypoints_2d")?;
            match body.len() {
                25 => {
                    pose.schema = Schema::Body25;
                    pose.body = body;
                }
                18 => {
                    for (joint, index) in body.into_iter().zip(COCO) {
                        pose.body[index] = joint;
                    }
                    if pose.body[9].enabled && pose.body[12].enabled {
                        pose.body[8] = Joint {
                            p: pose.body[9].p.midpoint(pose.body[12].p),
                            confidence: pose.body[9].confidence.min(pose.body[12].confidence),
                            enabled: true,
                            inferred: true,
                        };
                    }
                }
                0 => {}
                _ => return Err("body must contain 18 or 25 OpenPose joints".into()),
            }
            for (part, key, count) in [(1, "face_keypoints_2d", 70), (2, "hand_left_keypoints_2d", 21), (3, "hand_right_keypoints_2d", 21)] {
                let joints = read(key)?;
                if !joints.is_empty() {
                    if joints.len() != count && !(part == 1 && joints.len() == 68) {
                        return Err(format!("invalid landmark count in {key}"));
                    }
                    match part {
                        1 => {
                            pose.face = joints;
                            pose.parts.face = true;
                        }
                        2 => {
                            pose.left_hand = joints;
                            pose.parts.left_hand = true;
                        }
                        _ => {
                            pose.right_hand = joints;
                            pose.parts.right_hand = true;
                        }
                    }
                }
            }
            pose.validate()?;
            Ok(pose)
        })
        .collect()
}

pub fn person(pose: &Pose) -> Value {
    let values = |part: usize, indices: Vec<usize>| -> Vec<f64> {
        indices
            .into_iter()
            .flat_map(|i| {
                if !pose.visible(part, i) {
                    return [0., 0., 0.];
                }
                let Some(j) = pose.joints(part).and_then(|j| j.get(i)) else { return [0., 0., 0.] };
                let p = pose.frame * j.p;
                [p.x, p.y, f64::from(j.confidence)]
            })
            .collect()
    };
    json!({"person_id":[-1],"pose_keypoints_2d":values(0,if pose.schema==Schema::Coco18 {COCO.to_vec()}else{(0..25).collect()}),
        "face_keypoints_2d":if pose.parts.face {values(1,(0..pose.face.len()).collect())}else{vec![]},
        "hand_left_keypoints_2d":if pose.parts.left_hand {values(2,(0..21).collect())}else{vec![]},
        "hand_right_keypoints_2d":if pose.parts.right_hand {values(3,(0..21).collect())}else{vec![]},
        "pose_keypoints_3d":[],"face_keypoints_3d":[],"hand_left_keypoints_3d":[],"hand_right_keypoints_3d":[]})
}
