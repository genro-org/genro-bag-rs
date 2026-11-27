//! Preserve integer and decimal arithmetic when reducing Bag columns.
use super::*;
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive, Zero};
use std::cmp::Ordering;

#[derive(Clone)]
struct Decimal {
    coefficient: BigInt,
    exponent: i32,
}

fn unsupported() -> BagError {
    BagError::Query("unsupported numeric literal or exponent".into())
}
impl Decimal {
    fn new(text: &str) -> Result<Self, BagError> {
        let (mantissa, e) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
        let exp: i32 = e.parse().map_err(|_| unsupported())?;
        let (integer, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let coefficient = format!("{integer}{frac}")
            .parse()
            .map_err(|_| unsupported())?;
        let exponent = exp
            .checked_sub(i32::try_from(frac.len()).map_err(|_| unsupported())?)
            .ok_or_else(unsupported)?;
        Ok(Self {
            coefficient,
            exponent,
        })
    }
    fn integer(n: BigInt) -> Self {
        Self {
            coefficient: n,
            exponent: 0,
        }
    }
    fn float(n: f64) -> Self {
        let bits = n.to_bits();
        let mut m = BigInt::from(bits & ((1u64 << 52) - 1));
        let exp = ((bits >> 52) & 2047) as i32;
        if exp != 0 {
            m += 1u64 << 52
        }
        if n.is_sign_negative() {
            m = -m
        }
        let binary_exponent = exp.max(1) - 1023 - 52;
        if binary_exponent >= 0 {
            return Self::integer(m << (binary_exponent as usize));
        }
        Self {
            coefficient: m * BigInt::from(5u8).pow(binary_exponent.unsigned_abs()),
            exponent: binary_exponent,
        }
    }
    fn align(&self, exp: i32) -> Result<BigInt, BagError> {
        let delta = self.exponent.abs_diff(exp);
        // Avoid allocating in proportion to an untrusted exponent string.
        if delta > 16384 {
            return Err(unsupported());
        }
        Ok(&self.coefficient * BigInt::from(10u8).pow(delta))
    }
    fn digits(&self) -> usize {
        self.coefficient.abs().to_str_radix(10).len()
    }
    fn cmp(&self, b: &Self) -> Result<Ordering, BagError> {
        let a_sign = self.coefficient.sign();
        let b_sign = b.coefficient.sign();
        if a_sign != b_sign || self.coefficient.is_zero() {
            return Ok(a_sign.cmp(&b_sign));
        }
        let a_order = self.digits() as i64 + i64::from(self.exponent);
        let b_order = b.digits() as i64 + i64::from(b.exponent);
        if a_order != b_order {
            let c = a_order.cmp(&b_order);
            return Ok(if self.coefficient.is_negative() {
                c.reverse()
            } else {
                c
            });
        }
        let exponent = self.exponent.min(b.exponent);
        Ok(self.align(exponent)?.cmp(&b.align(exponent)?))
    }
    fn add(&self, b: &Self) -> Result<Self, BagError> {
        let exponent = self.exponent.min(b.exponent);
        let mut result = Self {
            coefficient: self.align(exponent)? + b.align(exponent)?,
            exponent,
        };
        // Python's default decimal context: 28 significant digits, half to even.
        let excess = result.digits().saturating_sub(28);
        if excess > 0 {
            let divisor = BigInt::from(10u8).pow(u32::try_from(excess).map_err(|_| unsupported())?);
            let rem = (&result.coefficient % &divisor).abs();
            let mut quotient = &result.coefficient / &divisor;
            let halfway = rem * 2u8;
            if halfway > divisor || (halfway == divisor && &quotient % 2u8 != BigInt::zero()) {
                quotient += result.coefficient.signum();
            }
            result.exponent = result
                .exponent
                .checked_add(i32::try_from(excess).map_err(|_| unsupported())?)
                .ok_or_else(unsupported)?;
            result.coefficient = quotient;
            if result.digits() > 28 {
                result.coefficient /= 10u8;
                result.exponent = result.exponent.checked_add(1).ok_or_else(unsupported)?;
            }
        }
        Ok(result)
    }
    fn text(self) -> String {
        let sign = if self.coefficient.is_negative() {
            "-"
        } else {
            ""
        };
        let mut s = self.coefficient.abs().to_str_radix(10);
        let adjusted = i64::from(self.exponent) + s.len() as i64 - 1;
        if self.exponent > 0 || adjusted < -6 {
            if s.len() > 1 {
                s.insert(1, '.')
            }
            return format!("{sign}{s}E{adjusted:+}");
        }
        if self.exponent < 0 {
            let digits = self.exponent.unsigned_abs() as usize;
            if s.len() <= digits {
                return format!("{sign}0.{}{s}", "0".repeat(digits - s.len()));
            }
            s.insert(s.len() - digits, '.');
        }
        format!("{sign}{s}")
    }
}

#[derive(Clone)]
enum Number {
    Int(BigInt),
    Real(f64),
    Decimal(Decimal),
}

impl Number {
    fn parse(value: &Value) -> Result<Option<Self>, BagError> {
        Ok(Some(match value {
            Value::Scalar(Json::Bool(b)) => Self::Int(BigInt::from(u8::from(*b))),
            Value::Scalar(Json::Number(n)) if n.is_i64() => {
                Self::Int(BigInt::from(n.as_i64().unwrap()))
            }
            Value::Scalar(Json::Number(n)) if n.is_u64() => {
                Self::Int(BigInt::from(n.as_u64().unwrap()))
            }
            Value::Scalar(Json::Number(n)) => Self::Real(n.as_f64().ok_or_else(unsupported)?),
            Value::Typed { text, dtype } if dtype == "R" => {
                let raw = text.parse::<f64>().map_err(|_| unsupported())?;
                if !raw.is_finite() {
                    return Err(BagError::Query("nonfinite real number".into()));
                }
                Self::Real(raw)
            }
            Value::Typed { text, dtype } if dtype == "L" => {
                Self::Int(text.parse().map_err(|_| unsupported())?)
            }
            Value::Typed { text, dtype } if dtype == "N" => Self::Decimal(Decimal::new(text)?),
            _ => return Ok(None),
        }))
    }
    fn exact(self) -> Decimal {
        match self {
            Self::Int(i) => Decimal::integer(i),
            Self::Real(v) => Decimal::float(v),
            Self::Decimal(v) => v,
        }
    }
    fn add(self, rhs: Self) -> Result<Self, BagError> {
        Ok(match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => Self::Int(a + b),
            (Self::Real(a), Self::Real(b)) => Self::Real(a + b),
            (Self::Int(i), Self::Real(r)) | (Self::Real(r), Self::Int(i)) => {
                Self::Real(i.to_f64().ok_or_else(unsupported)? + r)
            }
            (Self::Real(_), Self::Decimal(_)) | (Self::Decimal(_), Self::Real(_)) => {
                return Err(BagError::Query("cannot add Decimal and real values".into()))
            }
            (a, b) => Self::Decimal(a.exact().add(&b.exact())?),
        })
    }
    fn value(self) -> Result<Value, BagError> {
        Ok(match self {
            Self::Int(i) => {
                if let Some(i) = i.to_i64() {
                    i.into()
                } else if let Some(i) = i.to_u64() {
                    i.into()
                } else {
                    Value::Typed {
                        text: i.to_string(),
                        dtype: "L".into(),
                    }
                }
            }
            Self::Real(v) if v.is_finite() => v.into(),
            Self::Real(_) => return Err(BagError::Query("nonfinite numeric result".into())),
            Self::Decimal(d) => Value::Typed {
                text: d.text(),
                dtype: "N".into(),
            },
        })
    }
}

enum SortKey {
    Null,
    Number(Decimal),
    Text(String),
}
impl SortKey {
    fn new(value: Value, lower: bool) -> Result<Self, BagError> {
        if value.is_null() {
            return Ok(Self::Null);
        }
        if let Some(n) = Number::parse(&value)? {
            return Ok(Self::Number(n.exact()));
        }
        if let Value::Scalar(Json::String(s)) = value {
            return Ok(Self::Text(if lower { s.to_lowercase() } else { s }));
        }
        Err(BagError::Query("unsupported sort value".into()))
    }
    fn cmp(&self, b: &Self) -> Result<Ordering, BagError> {
        match (self, b) {
            (Self::Null, Self::Null) => Ok(Ordering::Equal),
            (Self::Null, _) => Ok(Ordering::Less),
            (_, Self::Null) => Ok(Ordering::Greater),
            (Self::Text(a), Self::Text(b)) => Ok(a.cmp(b)),
            (Self::Number(a), Self::Number(b)) => a.cmp(b),
            _ => Err(BagError::Query("sort keys are not comparable".into())),
        }
    }
}

impl Bag {
    pub fn sum(&self, what: &str, strict: bool) -> Result<Value, BagError> {
        self.sum_where(what, strict, |_| true)
    }
    pub fn sum_where(
        &self,
        what: &str,
        strict: bool,
        condition: impl Fn(&BagNode) -> bool,
    ) -> Result<Value, BagError> {
        let mut output = Vec::new();
        for column in what.split(',').map(str::trim) {
            let mut sum = Number::Int(BigInt::zero());
            let mut missing = false;
            for mut row in self.query_where(column, Default::default(), &condition) {
                match row.pop() {
                    Some(QueryCell::Value(v))
                        if v.is_null()
                            || matches!(v.as_ref(),Value::Scalar(Json::String(s)) if s.is_empty()) =>
                    {
                        missing = true
                    }
                    Some(QueryCell::Value(v)) => {
                        if let Some(n) = Number::parse(&v)? {
                            sum = sum.add(n)?
                        } else if strict {
                            return Err(BagError::Query(
                                "sum encountered a non-numeric value".into(),
                            ));
                        }
                    }
                    _ if strict => {
                        return Err(BagError::Query(
                            "sum encountered a non-numeric value".into(),
                        ))
                    }
                    _ => (),
                }
            }
            output.push(if strict && missing {
                Value::default()
            } else {
                sum.value()?
            });
        }
        if output.len() == 1 {
            Ok(output.pop().unwrap())
        } else {
            Ok(Value::List(output))
        }
    }

    pub fn sort(&mut self, spec: &str) -> Result<(), BagError> {
        let mut indices = (0..self.nodes.len()).collect::<Vec<_>>();
        for level in spec.split(',').rev() {
            let (column, mode) = level.trim().split_once(':').unwrap_or((level.trim(), "a"));
            let reverse = matches!(mode.trim(), "d" | "D");
            let lower = matches!(mode.trim(), "a" | "d");
            let mut keys = Vec::with_capacity(indices.len());
            for n in &mut self.nodes {
                let key = if column.eq_ignore_ascii_case("#k") {
                    n.label.as_str().into()
                } else if column.eq_ignore_ascii_case("#v") {
                    n.resolve_value(&Attrs::new())
                        .map_err(|e| BagError::Query(e.to_string()))?
                } else if column
                    .get(..3)
                    .is_some_and(|p| p.eq_ignore_ascii_case("#a."))
                {
                    n.attrs.get(&column[3..]).cloned().unwrap_or_default()
                } else {
                    match n
                        .resolve_value(&Attrs::new())
                        .map_err(|e| BagError::Query(e.to_string()))?
                    {
                        Value::Bag(mut b) => b
                            .get_item(column)
                            .map_err(|e| BagError::Query(e.to_string()))?
                            .unwrap_or_default(),
                        Value::Object(o) => o.get(column).cloned().unwrap_or_default(),
                        _ => Value::default(),
                    }
                };
                keys.push(SortKey::new(key, lower)?);
            }
            // Keep the original tree intact when different key types cannot be compared.
            let mut error = None;
            indices.sort_by(|&i, &j| match keys[i].cmp(&keys[j]) {
                Ok(order) => {
                    if reverse {
                        order.reverse()
                    } else {
                        order
                    }
                }
                Err(e) => {
                    error = Some(e);
                    Ordering::Equal
                }
            });
            if let Some(e) = error {
                return Err(e);
            }
        }
        let mut old: Vec<_> = self.nodes.drain(..).map(Some).collect();
        self.nodes = indices
            .into_iter()
            .map(|i| old[i].take().expect("index permutation"))
            .collect();
        Ok(())
    }
}
