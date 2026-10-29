//! UI Automation for the settings window, so Narrator and other screen readers can read and use
//! it: the window is a fragment root, and each section tab and each row with a control is a
//! child with a name, a role, its bounds, and Invoke (or Toggle, for a switch).

#![allow(non_upper_case_globals)]

use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{HWND, POINT, VARIANT_FALSE, VARIANT_TRUE};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::*;
use windows::Win32::UI::Accessibility::*;
use windows::core::{BSTR, Error, IUnknown, Interface, Result, implement};
use windows_core::IUnknownImpl;

use super::{Role, with_win};

/// The window: answers `WM_GETOBJECT`.
#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
pub struct Root {
    pub hwnd: HWND,
}

/// A tab or a row, by its place in the window's list of nodes.
#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IInvokeProvider, IToggleProvider)]
pub struct Node {
    hwnd: HWND,
    i: usize,
}

fn gone() -> Error {
    Error::from(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

fn none<T>() -> Result<T> {
    Err(Error::empty())
}

fn text(s: &str) -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        (*v.Anonymous.Anonymous).vt = VT_BSTR;
        (*v.Anonymous.Anonymous).Anonymous.bstrVal = ManuallyDrop::new(BSTR::from(s));
    }
    v
}

fn int(i: i32) -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        (*v.Anonymous.Anonymous).vt = VT_I4;
        (*v.Anonymous.Anonymous).Anonymous.lVal = i;
    }
    v
}

fn flag(b: bool) -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        (*v.Anonymous.Anonymous).vt = VT_BOOL;
        (*v.Anonymous.Anonymous).Anonymous.boolVal = if b { VARIANT_TRUE } else { VARIANT_FALSE };
    }
    v
}

fn node(hwnd: HWND, i: usize) -> Option<IRawElementProviderFragment> {
    let count = with_win(|w| w.nodes.len()).unwrap_or(0);
    (i < count).then(|| Node { hwnd, i }.into())
}

fn root(hwnd: HWND) -> IRawElementProviderFragmentRoot {
    Root { hwnd }.into()
}

/// Client DIPs to a screen rectangle in pixels.
fn screen(hwnd: HWND, r: windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F, scale: f32) -> UiaRect {
    let mut origin = POINT::default();
    unsafe {
        let _ = ClientToScreen(hwnd, &mut origin);
    }
    UiaRect {
        left: (origin.x as f32 + r.left * scale) as f64,
        top: (origin.y as f32 + r.top * scale) as f64,
        width: ((r.right - r.left) * scale) as f64,
        height: ((r.bottom - r.top) * scale) as f64,
    }
}

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> {
        none()
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(match id {
            UIA_NamePropertyId => text("Brim settings"),
            UIA_ControlTypePropertyId => int(UIA_WindowControlTypeId.0),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(self.hwnd) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let count = with_win(|w| w.nodes.len()).unwrap_or(0);
        match direction {
            NavigateDirection_FirstChild if count > 0 => node(self.hwnd, 0).ok_or_else(gone),
            NavigateDirection_LastChild if count > 0 => node(self.hwnd, count - 1).ok_or_else(gone),
            _ => none(),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        Ok(UiaRect::default())
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let mut origin = POINT::default();
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut origin);
        }
        let hit = with_win(|w| {
            let (x, y) = ((x as f32 - origin.x as f32) / w.scale, (y as f32 - origin.y as f32) / w.scale);
            w.nodes.iter().position(|n| x >= n.rect.left && x < n.rect.right && y >= n.rect.top && y < n.rect.bottom)
        });
        match hit.flatten() {
            Some(i) => node(self.hwnd, i).ok_or_else(gone),
            None => none(),
        }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        match with_win(|w| w.focused_node()).flatten() {
            Some(i) => node(self.hwnd, i).ok_or_else(gone),
            None => none(),
        }
    }
}

impl IRawElementProviderSimple_Impl for Node_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, id: UIA_PATTERN_ID) -> Result<IUnknown> {
        let role = with_win(|w| w.nodes.get(self.i).map(|n| n.role)).flatten().ok_or_else(gone)?;
        match (id, role) {
            (UIA_TogglePatternId, Role::Switch) => Ok(self.to_interface::<IToggleProvider>().into()),
            (UIA_InvokePatternId, Role::Switch) => none(),
            (UIA_InvokePatternId, _) => Ok(self.to_interface::<IInvokeProvider>().into()),
            _ => none(),
        }
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        with_win(|w| {
            let Some(n) = w.nodes.get(self.i) else { return Err(gone()) };
            let focused = w.focused_node() == Some(self.i);
            Ok(match id {
                UIA_NamePropertyId => text(&n.name),
                UIA_HelpTextPropertyId => text(&n.help),
                UIA_AutomationIdPropertyId => text(&format!("node{}", self.i)),
                UIA_ControlTypePropertyId => int(match n.role {
                    Role::Tab => UIA_TabItemControlTypeId,
                    Role::Switch => UIA_CheckBoxControlTypeId,
                    Role::Choice => UIA_ComboBoxControlTypeId,
                    Role::Slider => UIA_SliderControlTypeId,
                    Role::Field => UIA_EditControlTypeId,
                    Role::Button => UIA_ButtonControlTypeId,
                }
                .0),
                UIA_IsKeyboardFocusablePropertyId | UIA_IsEnabledPropertyId => flag(true),
                UIA_HasKeyboardFocusPropertyId => flag(focused),
                _ => VARIANT::default(),
            })
        })
        .ok_or_else(gone)?
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        none()
    }
}

impl IRawElementProviderFragment_Impl for Node_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        match direction {
            NavigateDirection_Parent => Ok(root(self.hwnd).cast()?),
            NavigateDirection_NextSibling => node(self.hwnd, self.i + 1).map_or_else(none, Ok),
            NavigateDirection_PreviousSibling if self.i > 0 => node(self.hwnd, self.i - 1).map_or_else(none, Ok),
            _ => none(),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        unsafe {
            let ids = SafeArrayCreateVector(VT_I4, 0, 2);
            for (at, v) in [(0i32, UiaAppendRuntimeId as i32), (1, self.i as i32)] {
                SafeArrayPutElement(ids, &at, &v as *const i32 as _)?;
            }
            Ok(ids)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        with_win(|w| w.nodes.get(self.i).map(|n| screen(self.hwnd, n.rect, w.scale))).flatten().ok_or_else(gone)
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        super::focus_node(self.i);
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(root(self.hwnd))
    }
}

impl IInvokeProvider_Impl for Node_Impl {
    fn Invoke(&self) -> Result<()> {
        super::activate_node(self.i);
        Ok(())
    }
}

impl IToggleProvider_Impl for Node_Impl {
    fn Toggle(&self) -> Result<()> {
        super::activate_node(self.i);
        Ok(())
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        let on = with_win(|w| w.nodes.get(self.i).and_then(|n| n.on)).flatten().ok_or_else(gone)?;
        Ok(if on { ToggleState_On } else { ToggleState_Off })
    }
}

/// Tell listening screen readers that the keyboard moved to node `i`.
pub fn focus_changed(hwnd: HWND, i: usize) {
    unsafe {
        if UiaClientsAreListening().as_bool()
            && let Some(n) = node(hwnd, i)
        {
            let _ = UiaRaiseAutomationEvent(&n.cast::<IRawElementProviderSimple>().unwrap(), UIA_AutomationFocusChangedEventId);
        }
    }
}
