use windows::Win32::UI::Accessibility::*;

#[derive(Default)]
pub(super) struct Support {
    pub(super) total: usize,
    containers: usize,
    pub(super) text: usize,
    child: usize,
    value: usize,
    denied: usize,
    errors: usize,
}

impl Support {
    pub(super) fn inspect(&mut self, node: &IUIAutomationElement) -> windows::core::Result<()> {
        // SAFETY: all COM interfaces remain on the calling MTA. Only capability
        // identifiers and control types are queried, never their user data.
        unsafe {
            let kind = node.CurrentControlType()?;
            self.total += 1;
            self.containers +=
                usize::from(kind == UIA_WindowControlTypeId || kind == UIA_PaneControlTypeId);
            let mut has = |id| match node.GetCurrentPattern(id) {
                Ok(_) => true,
                Err(e) => {
                    if e.code() == windows::Win32::Foundation::E_ACCESSDENIED {
                        self.denied += 1;
                    } else if e.code().is_err() && e.code().0 as u32 != UIA_E_NOTSUPPORTED {
                        self.errors += 1;
                    }
                    false
                }
            };
            self.text += usize::from(has(UIA_TextPatternId) || has(UIA_TextPattern2Id));
            self.child += usize::from(has(UIA_TextChildPatternId));
            self.value += usize::from(has(UIA_ValuePatternId));
        }
        Ok(())
    }

    pub(super) fn report(&self, limited: bool) -> String {
        let label = if self.text > 0 || self.child > 0 {
            "有文本接口，需进一步核对选区。"
        } else if self.denied > 0 {
            "接口查询被拒绝，无法确定选区支持情况。"
        } else if self.errors > 0 {
            "接口查询有错误，无法确定选区支持情况。"
        } else if limited {
            "仅完成部分检查，未发现文本接口。"
        } else {
            "未取得文本接口。请手动复制整条密文后用 V 查看。"
        };
        format!("{label}\n检查范围：{}\n控件 {}，窗口或面板 {}\n文本接口 {}，文本子项 {}，值接口 {}，拒绝访问 {}，其他错误 {}",
            if limited { "前 32 个控件" } else { "当前窗口" },
            self.total, self.containers, self.text, self.child, self.value, self.denied, self.errors)
    }
}
