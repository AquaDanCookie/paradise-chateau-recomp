//! Plain data model for serialized values. Resource references stay symbolic.
use crate::math::*;

#[derive(Clone, Debug)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    StringName(String),
    NodePath(String),
    Vector2(Vector2),
    Vector2i(Vector2i),
    Rect2(Rect2),
    Rect2i(Rect2i),
    Vector3(Vector3),
    Vector3i(Vector3i),
    Vector4(Vector4),
    Plane(Plane),
    Quaternion(Quaternion),
    Aabb(Aabb),
    Basis(Basis),
    Transform3D(Transform3D),
    Transform2D(Transform2D),
    Projection([f32; 16]),
    Color(Color),
    External(usize),
    Internal(usize),
    Dictionary(Vec<(Value, Value)>),
    Array(Vec<Value>),
    Bytes(Vec<u8>),
    Ints(Vec<i32>),
    Longs(Vec<i64>),
    Floats(Vec<f32>),
    Doubles(Vec<f64>),
    Strings(Vec<String>),
    Vector2s(Vec<Vector2>),
    Vector3s(Vec<Vector3>),
    Colors(Vec<Color>),
    Vector4s(Vec<Vector4>),
}
impl Value {
    pub fn as_str(&self) -> &str {
        match self {
            Value::String(s) | Value::StringName(s) | Value::NodePath(s) => s,
            _ => "",
        }
    }
}
