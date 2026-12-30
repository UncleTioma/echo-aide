//! Compositor effects. windows-rs has no effect classes, so we implement
//! `IGraphicsEffect` + `IGraphicsEffectSource` + `IGraphicsEffectD2D1Interop` ourselves:
//! one small generic object that names a Direct2D effect (CLSID), its properties by
//! index, its inputs, and which named properties the compositor may animate.
//!
//! Animatable property path is `"<effect name>.<property>"`, e.g. `"Blur.BlurAmount"`.

use std::cell::RefCell;

use windows::core::{implement, Interface, Result, GUID, HSTRING, PCWSTR};
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffect_Impl};
use windows::Win32::Foundation::{E_BOUNDS, E_INVALIDARG};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1Blend, CLSID_D2D1ColorMatrix, CLSID_D2D1Composite, CLSID_D2D1Flood, CLSID_D2D1GaussianBlur,
    CLSID_D2D1Saturation,
};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl, GRAPHICS_EFFECT_PROPERTY_MAPPING,
    GRAPHICS_EFFECT_PROPERTY_MAPPING_COLOR_TO_VECTOR4, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
};
use windows::UI::Composition::{CompositionEffectBrush, CompositionEffectSourceParameter, Compositor};

use crate::Color;

/// `D2D1_GAUSSIANBLUR_OPTIMIZATION`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlurOptimization {
    Speed = 0,
    Balanced = 1,
    Quality = 2,
}

/// `D2D1_BORDER_MODE`. `Hard` keeps the edge opaque (needed for backdrops).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderMode {
    Soft = 0,
    Hard = 1,
}

/// `D2D1_COMPOSITE_MODE` (the ones we use).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompositeMode {
    SourceOver = 0,
    DestinationOver = 1,
    SourceIn = 2,
    SourceAtop = 6,
    Plus = 12,
}

/// `D2D1_BLEND_MODE` (the ones we use).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendMode {
    Multiply = 0,
    Screen = 1,
    Overlay = 3,
    SoftLight = 14,
}

/// One named property the compositor may animate: `name` -> property `index` of the D2D effect.
struct Mapping {
    name: &'static str,
    index: u32,
    kind: GRAPHICS_EFFECT_PROPERTY_MAPPING,
}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct D2dEffect {
    name: RefCell<HSTRING>,
    clsid: GUID,
    props: Vec<IPropertyValue>,
    mappings: Vec<Mapping>,
    sources: Vec<IGraphicsEffectSource>,
}

impl IGraphicsEffect_Impl for D2dEffect_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }
    fn SetName(&self, name: &HSTRING) -> Result<()> {
        *self.name.borrow_mut() = name.clone();
        Ok(())
    }
}

impl windows::Graphics::Effects::IGraphicsEffectSource_Impl for D2dEffect_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for D2dEffect_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.clsid)
    }

    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        // SAFETY: the compositor passes a valid NUL-terminated name.
        let wanted = unsafe { name.to_string() }.map_err(|_| windows::core::Error::from(E_INVALIDARG))?;
        let m =
            self.mappings.iter().find(|m| m.name == wanted).ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
        // SAFETY: out pointers are valid per the interface contract.
        unsafe {
            index.write(m.index);
            mapping.write(m.kind);
        }
        Ok(())
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.props.len() as u32)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        self.props.get(index as usize).cloned().ok_or_else(|| windows::core::Error::from(E_BOUNDS))
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        self.sources.get(index as usize).cloned().ok_or_else(|| windows::core::Error::from(E_BOUNDS))
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(self.sources.len() as u32)
    }
}

fn pv_f32(v: f32) -> Result<IPropertyValue> {
    PropertyValue::CreateSingle(v)?.cast()
}

fn pv_u32(v: u32) -> Result<IPropertyValue> {
    PropertyValue::CreateUInt32(v)?.cast()
}

fn pv_f32s(v: &[f32]) -> Result<IPropertyValue> {
    PropertyValue::CreateSingleArray(v)?.cast()
}

/// A node of an effect graph. Cheap to clone (COM reference).
#[derive(Clone)]
pub struct Effect(IGraphicsEffect);

impl Effect {
    fn make(
        name: &str,
        clsid: GUID,
        props: Vec<IPropertyValue>,
        mappings: Vec<Mapping>,
        sources: Vec<IGraphicsEffectSource>,
    ) -> Result<Effect> {
        let e = D2dEffect { name: RefCell::new(HSTRING::from(name)), clsid, props, mappings, sources };
        Ok(Effect(IGraphicsEffect::from(e)))
    }

    /// The graph input named `name`; bind it with `CompositionEffectBrush::SetSourceParameter`.
    pub fn source_parameter(name: &str) -> Result<IGraphicsEffectSource> {
        CompositionEffectSourceParameter::Create(&HSTRING::from(name))?.cast()
    }

    /// Gaussian blur. `amount` is the standard deviation in pixels; animatable as `"<name>.BlurAmount"`.
    pub fn gaussian_blur(
        name: &str,
        input: &IGraphicsEffectSource,
        amount: f32,
        optimization: BlurOptimization,
        border: BorderMode,
    ) -> Result<Effect> {
        Self::make(
            name,
            CLSID_D2D1GaussianBlur,
            vec![pv_f32(amount)?, pv_u32(optimization as u32)?, pv_u32(border as u32)?],
            vec![Mapping { name: "BlurAmount", index: 0, kind: GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT }],
            vec![input.clone()],
        )
    }

    /// Saturation 0..1 (1 = unchanged), above 1 boosts. Animatable as `"<name>.Saturation"`.
    pub fn saturation(name: &str, input: &IGraphicsEffectSource, saturation: f32) -> Result<Effect> {
        Self::make(
            name,
            CLSID_D2D1Saturation,
            vec![pv_f32(saturation)?],
            vec![Mapping { name: "Saturation", index: 0, kind: GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT }],
            vec![input.clone()],
        )
    }

    /// 5x4 colour matrix, row-major as in `D2D1_MATRIX_5X4_F` (rows: R, G, B, A, offset).
    /// Not animatable (the compositor has no 5x4 matrix property).
    pub fn color_matrix(name: &str, input: &IGraphicsEffectSource, m: &[f32; 20]) -> Result<Effect> {
        // The compositor asks for all three properties: matrix, alpha mode (premultiplied), clamp.
        let props = vec![pv_f32s(m)?, pv_u32(1)?, PropertyValue::CreateBoolean(false)?.cast()?];
        Self::make(name, CLSID_D2D1ColorMatrix, props, vec![], vec![input.clone()])
    }

    /// A tint as a colour matrix that keeps alpha and mixes `tint` over the picture by `tint.a`.
    pub fn tint_matrix(name: &str, input: &IGraphicsEffectSource, tint: Color) -> Result<Effect> {
        Self::color_matrix(name, input, &tint_matrix_values(tint))
    }

    /// A flat colour (straight alpha). Animatable as `"<name>.Color"` (a `Color` value).
    pub fn flood(name: &str, color: Color) -> Result<Effect> {
        Self::make(
            name,
            CLSID_D2D1Flood,
            vec![pv_f32s(&[color.r, color.g, color.b, color.a])?],
            vec![Mapping { name: "Color", index: 0, kind: GRAPHICS_EFFECT_PROPERTY_MAPPING_COLOR_TO_VECTOR4 }],
            vec![],
        )
    }

    /// Porter-Duff composite of `inputs` (first is the destination).
    pub fn composite(name: &str, mode: CompositeMode, inputs: &[IGraphicsEffectSource]) -> Result<Effect> {
        Self::make(name, CLSID_D2D1Composite, vec![pv_u32(mode as u32)?], vec![], inputs.to_vec())
    }

    /// Blend `foreground` over `background` with a blend mode.
    pub fn blend(
        name: &str,
        mode: BlendMode,
        background: &IGraphicsEffectSource,
        foreground: &IGraphicsEffectSource,
    ) -> Result<Effect> {
        Self::make(
            name,
            CLSID_D2D1Blend,
            vec![pv_u32(mode as u32)?],
            vec![],
            vec![background.clone(), foreground.clone()],
        )
    }

    /// This node as an input of another node.
    pub fn as_source(&self) -> Result<IGraphicsEffectSource> {
        self.0.cast()
    }

    /// The effect object to give to the compositor.
    pub fn effect(&self) -> &IGraphicsEffect {
        &self.0
    }

    /// Makes a brush factory and one brush. `animatable` lists `"Name.Property"` paths the
    /// brush's `Properties()` may animate. Bind graph inputs with `SetSourceParameter`.
    pub fn create_brush(&self, compositor: &Compositor, animatable: &[&str]) -> Result<CompositionEffectBrush> {
        let names: Vec<HSTRING> = animatable.iter().map(|s| HSTRING::from(*s)).collect();
        let list = windows_collections::IIterable::<HSTRING>::from(names);
        let factory = compositor.CreateEffectFactoryWithProperties(&self.0, &list)?;
        factory.CreateBrush()
    }
}

/// Matrix of `Effect::tint_matrix`: `out = in * (1 - a) + tint * a`, alpha unchanged.
pub fn tint_matrix_values(tint: Color) -> [f32; 20] {
    let k = 1.0 - tint.a;
    #[rustfmt::skip]
    let m = [
        k, 0.0, 0.0, 0.0,
        0.0, k, 0.0, 0.0,
        0.0, 0.0, k, 0.0,
        0.0, 0.0, 0.0, 1.0,
        tint.r * tint.a, tint.g * tint.a, tint.b * tint.a, 0.0,
    ];
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every builder must be accepted by the real compositor, not only compile.
    #[test]
    fn compositor_accepts_every_effect() {
        let gfx = crate::Gfx::new().expect("compositor");
        let c = gfx.compositor();
        let src = Effect::source_parameter("backdrop").unwrap();
        let blur = Effect::gaussian_blur("Blur", &src, 8.0, BlurOptimization::Balanced, BorderMode::Hard).unwrap();
        let brush = blur.create_brush(c, &["Blur.BlurAmount"]).expect("blur");
        let anim = c.CreateScalarKeyFrameAnimation().unwrap();
        anim.InsertKeyFrame(1.0, 20.0).unwrap();
        brush.StartAnimation(&HSTRING::from("Blur.BlurAmount"), &anim).expect("animate blur");

        let flood = Effect::flood("Tint", Color::hex(0x102030, 0.5)).unwrap();
        let sat = Effect::saturation("Sat", &src, 1.3).unwrap();
        let graphs = [
            (Effect::saturation("Sat", &src, 0.0).unwrap(), "Sat.Saturation"),
            (
                Effect::composite("Mix", CompositeMode::SourceOver, &[src.clone(), flood.as_source().unwrap()])
                    .unwrap(),
                "Tint.Color",
            ),
            (Effect::blend("Blend", BlendMode::Multiply, &src, &sat.as_source().unwrap()).unwrap(), "Sat.Saturation"),
        ];
        for (effect, animatable) in graphs {
            effect.create_brush(c, &[animatable]).expect(animatable);
        }
        Effect::tint_matrix("Matrix", &src, Color::hex(0xff0000, 0.2))
            .unwrap()
            .create_brush(c, &[])
            .expect("color matrix");
    }

    #[test]
    fn tint_matrix_mixes_and_keeps_alpha() {
        let m = tint_matrix_values(Color::rgba(1.0, 0.0, 0.0, 0.25));
        // Rows are input channels: red in -> 0.75, offset row adds 0.25 red.
        assert_eq!(m[0], 0.75);
        assert_eq!(m[15], 1.0);
        assert_eq!(m[16], 0.25);
        assert_eq!(m[17], 0.0);
        assert_eq!(m[19], 0.0);
    }
}
