//! The system keyboard for names. SDL's own text input opens it empty, and
//! a rename starts from the current name, so this opens the IME dialog
//! itself. SDL's GXM renderer updates common dialogs as it presents, so
//! the frontend presents every frame while the keyboard is up.

use vitasdk_sys::{
    SCE_COMMON_DIALOG_MAGIC_NUMBER, SCE_COMMON_DIALOG_STATUS_FINISHED, SCE_IME_DIALOG_BUTTON_ENTER, SCE_IME_DIALOG_TEXTBOX_MODE_WITH_CLEAR,
    SCE_IME_LANGUAGE_ENGLISH, SCE_IME_TYPE_DEFAULT, SceImeDialogParam, SceImeDialogResult, sceImeDialogGetResult, sceImeDialogGetStatus,
    sceImeDialogInit, sceImeDialogTerm,
};

use crate::log::log;

/// The longest name exFAT takes, in UTF-16 units.
const MAX_TEXT: usize = 255;
/// `sceImeDialogParamInit`'s SDK version.
const SDK_VERSION: u32 = 0x0315_0021;

pub struct Ime {
    title: Vec<u16>,
    initial: Vec<u16>,
    buffer: Vec<u16>,
    open: bool,
}

impl Ime {
    pub fn new() -> Ime {
        Ime { title: Vec::new(), initial: Vec::new(), buffer: vec![0; MAX_TEXT + 1], open: false }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens the keyboard with `text` in it. False when the system
    /// refused, such as when another dialog is up.
    pub fn open(&mut self, title: &str, text: &str) -> bool {
        if self.open {
            return true;
        }
        self.title = title.encode_utf16().chain(std::iter::once(0)).collect();
        self.initial = text.encode_utf16().take(MAX_TEXT).chain(std::iter::once(0)).collect();
        self.buffer.iter_mut().for_each(|c| *c = 0);
        // SAFETY: an all-zero SceImeDialogParam is valid; the fields set
        // below are what sceImeDialogParamInit and the dialog need, and
        // the strings outlive the dialog because self owns them.
        let r = unsafe {
            let mut p: SceImeDialogParam = std::mem::zeroed();
            p.sdkVersion = SDK_VERSION;
            p.commonParam.magic = SCE_COMMON_DIALOG_MAGIC_NUMBER.wrapping_add(&p.commonParam as *const _ as u32);
            p.supportedLanguages = SCE_IME_LANGUAGE_ENGLISH as u64;
            p.type_ = SCE_IME_TYPE_DEFAULT;
            p.textBoxMode = SCE_IME_DIALOG_TEXTBOX_MODE_WITH_CLEAR;
            p.maxTextLength = MAX_TEXT as u32;
            p.title = self.title.as_ptr();
            p.initialText = self.initial.as_mut_ptr();
            p.inputTextBuffer = self.buffer.as_mut_ptr();
            sceImeDialogInit(&p)
        };
        if r < 0 {
            log!("the keyboard didn't open: {:#010x}", r as u32);
            return false;
        }
        self.open = true;
        true
    }

    /// Once the keyboard closes: `Some(Some(text))` for OK, `Some(None)`
    /// for cancel. `None` while it's still up.
    pub fn poll(&mut self) -> Option<Option<String>> {
        if !self.open {
            return None;
        }
        // SAFETY: plain queries on the dialog opened above.
        if unsafe { sceImeDialogGetStatus() } != SCE_COMMON_DIALOG_STATUS_FINISHED {
            return None;
        }
        let mut result: SceImeDialogResult = unsafe { std::mem::zeroed() };
        unsafe { sceImeDialogGetResult(&mut result) };
        let text = (result.button == SCE_IME_DIALOG_BUTTON_ENTER as i32).then(|| {
            let end = self.buffer.iter().position(|&c| c == 0).unwrap_or(self.buffer.len());
            String::from_utf16_lossy(&self.buffer[..end])
        });
        unsafe { sceImeDialogTerm() };
        self.open = false;
        Some(text)
    }
}
