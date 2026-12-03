//! Automatic parser and symbol resolver for installed Microsoft Xbox GDK headers.
//!
//! Discovers GDK headers from `LATTICE_GDK_ROOT`, `GameDK`, or the default
//! `C:\Program Files (x86)\Microsoft GDK\261000` tree, parses C monolithic
//! `*_Function_Table` structs in `gen9\d3d12_xs.h`, flattens inheritance into
//! zero-based COM vtable slot tables, and indexes GDK `HRESULT` constants.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedGdkMethod {
    pub interface: String,
    pub slot: usize,
    pub byte_offset: usize,
    pub method: String,
    pub header: String,
}

#[derive(Debug, Clone)]
enum TableEntry {
    Embed(String),
    Method(String),
}

#[derive(Debug, Default)]
pub struct GdkHeaderIndex {
    gdk_root: Option<PathBuf>,
    tables: BTreeMap<String, Vec<String>>,
    hresults: HashMap<i32, String>,
    header_files: Vec<String>,
}

static GLOBAL_INDEX: OnceLock<GdkHeaderIndex> = OnceLock::new();

impl GdkHeaderIndex {
    pub fn global() -> &'static Self {
        GLOBAL_INDEX.get_or_init(Self::load_default)
    }

    pub fn discover_gdk_root() -> Option<PathBuf> {
        let mut candidates = Vec::new();
        for key in ["LATTICE_GDK_ROOT", "GameDK"] {
            if let Some(val) = std::env::var_os(key) {
                let p = PathBuf::from(val);
                if !p.as_os_str().is_empty() {
                    candidates.push(p.join("261000"));
                    candidates.push(p);
                }
            }
        }
        candidates.push(PathBuf::from(r"C:\Program Files (x86)\Microsoft GDK\261000"));
        candidates.into_iter().find(|root| {
            root.join(r"xbox\include\gen9\d3d12_xs.h").is_file()
                || root.join(r"xbox\include\dstorageerr.h").is_file()
        })
    }

    pub fn load_default() -> Self {
        let gdk_root = Self::discover_gdk_root();
        let mut idx = Self {
            gdk_root: gdk_root.clone(),
            ..Self::default()
        };
        idx.seed_standard_hresults();

        let Some(root) = gdk_root else {
            return idx;
        };

        let d3d12_path = root.join(r"xbox\include\gen9\d3d12_xs.h");
        if let Ok(text) = std::fs::read_to_string(&d3d12_path) {
            idx.header_files.push(d3d12_path.display().to_string());
            let mut raw = HashMap::new();
            parse_function_tables(&text, &mut raw);
            let resolved = flatten_tables(&raw);
            idx.tables.extend(resolved);
            parse_hresult_defines(&text, &mut idx.hresults);
        }

        for rel in [
            r"xbox\include\dstorageerr.h",
            r"xbox\include\gen9\dstorage_xs.h",
            r"xbox\include\gen9\xg_xs.h",
            r"xbox\include\GameInput.h",
        ] {
            let p = root.join(rel);
            if let Ok(text) = std::fs::read_to_string(&p) {
                idx.header_files.push(p.display().to_string());
                parse_hresult_defines(&text, &mut idx.hresults);
            }
        }

        idx
    }

    pub fn parse_from_str(header_name: &str, content: &str) -> Self {
        let mut idx = Self::default();
        idx.seed_standard_hresults();
        idx.header_files.push(header_name.to_string());
        let mut raw = HashMap::new();
        parse_function_tables(content, &mut raw);
        idx.tables = flatten_tables(&raw);
        parse_hresult_defines(content, &mut idx.hresults);
        idx
    }

    fn seed_standard_hresults(&mut self) {
        const STD: &[(u32, &str)] = &[
            (0x0000_0000, "S_OK"),
            (0x0000_0001, "S_FALSE"),
            (0x8000_000A, "E_PENDING"),
            (0x8000_4001, "E_NOTIMPL"),
            (0x8000_4002, "E_NOINTERFACE"),
            (0x8000_4003, "E_POINTER"),
            (0x8000_4004, "E_ABORT"),
            (0x8000_4005, "E_FAIL"),
            (0x8000_FFFF, "E_UNEXPECTED"),
            (0x8007_0002, "HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)"),
            (0x8007_0003, "HRESULT_FROM_WIN32(ERROR_PATH_NOT_FOUND)"),
            (0x8007_0005, "E_ACCESSDENIED"),
            (0x8007_0006, "E_HANDLE"),
            (0x8007_000E, "E_OUTOFMEMORY"),
            (0x8007_0057, "E_INVALIDARG"),
            (0x8007_007A, "HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER)"),
            (0x8007_007E, "HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND)"),
            (0x8007_0490, "HRESULT_FROM_WIN32(ERROR_NOT_FOUND)"),
            (0x887A_0001, "DXGI_ERROR_INVALID_CALL"),
            (0x887A_0002, "DXGI_ERROR_NOT_FOUND"),
            (0x887A_0004, "DXGI_ERROR_UNSUPPORTED"),
            (0x887A_0005, "DXGI_ERROR_DEVICE_REMOVED"),
            (0x887A_0006, "DXGI_ERROR_DEVICE_HUNG"),
            (0x887A_0007, "DXGI_ERROR_DEVICE_RESET"),
            (0x887A_0020, "DXGI_ERROR_DRIVER_INTERNAL_ERROR"),
            (0x887A_0026, "DXGI_ERROR_ACCESS_DENIED"),
            (0x887E_0001, "D3D12_ERROR_ADAPTER_NOT_FOUND"),
            (0x887E_0002, "D3D12_ERROR_DRIVER_VERSION_MISMATCH"),
            (0x8924_0001, "E_DSTORAGE_INVALID_FILE"),
        ];
        for &(code, name) in STD {
            self.hresults.insert(code as i32, (*name).to_string());
        }
    }

    pub fn gdk_root(&self) -> Option<&Path> {
        self.gdk_root.as_deref()
    }

    pub fn header_files(&self) -> &[String] {
        &self.header_files
    }

    pub fn table_count(&self) -> usize {
        self.tables.len()
    }

    pub fn method_count(&self) -> usize {
        self.tables.values().map(Vec::len).sum()
    }

    pub fn hresult_count(&self) -> usize {
        self.hresults.len()
    }

    pub fn normalize_interface_name<'a>(&self, iface: &'a str) -> String {
        let trimmed = iface.trim();
        let mapped = match trimmed {
            "XboxDevice" | "ID3D12Device" | "ID3D12Device11" | "D3D12Device11" => {
                "D3D12Device11_Function_Table"
            }
            "XboxGraphicsCommandList"
            | "ID3D12GraphicsCommandList"
            | "ID3D12GraphicsCommandList8"
            | "D3D12GraphicsCommandList8" => "D3D12GraphicsCommandList8_Function_Table",
            "XboxCommandQueue" | "ID3D12CommandQueue" | "D3D12CommandQueue" => {
                "D3D12CommandQueue_Function_Table"
            }
            "XboxResource" | "ID3D12Resource" | "ID3D12Resource2" | "D3D12Resource2" => {
                "D3D12Resource2_Function_Table"
            }
            "XboxFence" | "ID3D12Fence" | "ID3D12Fence1" | "D3D12Fence1" => {
                "D3D12Fence1_Function_Table"
            }
            "XboxHeap" | "ID3D12Heap" | "ID3D12Heap1" | "D3D12Heap1" => {
                "D3D12Heap1_Function_Table"
            }
            "XboxDescriptorHeap" | "ID3D12DescriptorHeap" | "D3D12DescriptorHeap" => {
                "D3D12DescriptorHeap_Function_Table"
            }
            "XboxRootSignature" | "ID3D12RootSignature" | "D3D12RootSignature" => {
                "D3D12RootSignature_Function_Table"
            }
            "XboxPipelineState" | "ID3D12PipelineState" | "D3D12PipelineState" => {
                "D3D12PipelineState_Function_Table"
            }
            "XboxCommandAllocator"
            | "ID3D12CommandAllocator"
            | "D3D12CommandAllocator" => "D3D12CommandAllocator_Function_Table",
            "XboxQueryHeap" | "ID3D12QueryHeap" | "D3D12QueryHeap" => {
                "D3D12QueryHeap_Function_Table"
            }
            "XboxCommandSignature" | "ID3D12CommandSignature" | "D3D12CommandSignature" => {
                "D3D12CommandSignature_Function_Table"
            }
            _ => "",
        };
        if !mapped.is_empty() && self.tables.contains_key(mapped) {
            return mapped.to_string();
        }
        if self.tables.contains_key(trimmed) {
            return trimmed.to_string();
        }
        let no_i = trimmed.strip_prefix('I').unwrap_or(trimmed);
        let candidate = if no_i.ends_with("_Function_Table") {
            no_i.to_string()
        } else {
            format!("{no_i}_Function_Table")
        };
        if self.tables.contains_key(&candidate) {
            return candidate;
        }
        let with_orig = format!("{trimmed}_Function_Table");
        if self.tables.contains_key(&with_orig) {
            return with_orig;
        }
        trimmed.to_string()
    }

    pub fn resolve_vtable_slot(&self, iface: &str, slot: usize) -> Option<ResolvedGdkMethod> {
        let tbl_name = self.normalize_interface_name(iface);
        let methods = self.tables.get(&tbl_name)?;
        let method = methods.get(slot)?.clone();
        let short_iface = tbl_name
            .strip_suffix("_Function_Table")
            .unwrap_or(&tbl_name)
            .to_string();
        Some(ResolvedGdkMethod {
            interface: format!("I{short_iface}").replace("IGraphicsUnknown", "IGraphicsUnknown"),
            slot,
            byte_offset: slot.saturating_mul(std::mem::size_of::<usize>()),
            method,
            header: "d3d12_xs.h".to_string(),
        })
    }

    pub fn resolve_vtable_offset(
        &self,
        iface: &str,
        byte_offset: usize,
    ) -> Option<ResolvedGdkMethod> {
        let ptr_size = std::mem::size_of::<usize>();
        if ptr_size == 0 || byte_offset % ptr_size != 0 {
            return None;
        }
        self.resolve_vtable_slot(iface, byte_offset / ptr_size)
    }

    pub fn resolve_hresult(&self, hr: i32) -> Option<String> {
        self.hresults.get(&hr).cloned()
    }
}

fn strip_comments(line: &str, in_block_comment: &mut bool) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < bytes.len() {
        if *in_block_comment {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            *in_block_comment = true;
            i += 2;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            break;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn parse_function_tables(text: &str, out: &mut HashMap<String, Vec<TableEntry>>) {
    let mut current_table: Option<String> = None;
    let mut entries: Vec<TableEntry> = Vec::new();
    let mut brace_depth = 0i32;
    let mut in_block_comment = false;

    for raw_line in text.lines() {
        let clean = strip_comments(raw_line, &mut in_block_comment);
        let trimmed = clean.trim();
        if trimmed.is_empty() {
            continue;
        }

        if current_table.is_none() {
            if let Some(rest) = trimmed.strip_prefix("struct") {
                let after = rest.trim_start();
                let ident: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if ident.ends_with("_Function_Table") && !trimmed.contains(';') {
                    current_table = Some(ident);
                    entries.clear();
                    brace_depth = i32::from(trimmed.contains('{'));
                }
            }
            continue;
        }

        for ch in trimmed.chars() {
            if ch == '{' {
                brace_depth += 1;
            } else if ch == '}' {
                brace_depth -= 1;
            }
        }

        if let Some(method) = extract_fn_ptr_name(trimmed) {
            entries.push(TableEntry::Method(method));
        } else if let Some(base_tbl) = extract_embedded_table(trimmed) {
            entries.push(TableEntry::Embed(base_tbl));
        }

        if brace_depth <= 0 && trimmed.ends_with(';') {
            if let Some(name) = current_table.take() {
                out.insert(name, std::mem::take(&mut entries));
            }
            brace_depth = 0;
        }
    }
}

fn extract_fn_ptr_name(line: &str) -> Option<String> {
    let marker = line.find("D3DAPI*")?;
    let after = line[marker + "D3DAPI*".len()..].trim_start();
    let end = after.find(')')?;
    let name = after[..end].trim();
    if !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        Some(name.to_string())
    } else {
        None
    }
}

fn extract_embedded_table(line: &str) -> Option<String> {
    if !line.ends_with(';') || line.contains('(') {
        return None;
    }
    let parts: Vec<&str> = line.trim_end_matches(';').split_whitespace().collect();
    if parts.len() == 2 && parts[0].ends_with("_Function_Table") {
        Some(parts[0].to_string())
    } else {
        None
    }
}

fn flatten_tables(raw: &HashMap<String, Vec<TableEntry>>) -> BTreeMap<String, Vec<String>> {
    fn resolve(
        name: &str,
        raw: &HashMap<String, Vec<TableEntry>>,
        cache: &mut BTreeMap<String, Vec<String>>,
        visiting: &mut Vec<String>,
    ) -> Vec<String> {
        if let Some(existing) = cache.get(name) {
            return existing.clone();
        }
        if visiting.iter().any(|n| n == name) {
            return Vec::new();
        }
        visiting.push(name.to_string());
        let mut flat = Vec::new();
        if let Some(entries) = raw.get(name) {
            for e in entries {
                match e {
                    TableEntry::Embed(base) => {
                        flat.extend(resolve(base, raw, cache, visiting));
                    }
                    TableEntry::Method(m) => flat.push(m.clone()),
                }
            }
        }
        visiting.pop();
        cache.insert(name.to_string(), flat.clone());
        flat
    }

    let mut cache = BTreeMap::new();
    let mut visiting = Vec::new();
    for name in raw.keys() {
        resolve(name, raw, &mut cache, &mut visiting);
    }
    cache
}

fn parse_hresult_defines(text: &str, out: &mut HashMap<i32, String>) {
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        let Some(rest) = trimmed.strip_prefix("#define") else {
            continue;
        };
        let rest = rest.trim_start();
        let mut parts = rest.split_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        if !(name.starts_with("E_")
            || name.starts_with("DXGI_ERROR_")
            || name.starts_with("D3D12_ERROR_")
            || name.starts_with("DSTORAGE_")
            || name.starts_with("GAMEINPUT_")
            || name.starts_with("FACILITY_")
            || name.starts_with("XG_E_"))
        {
            continue;
        }
        let remainder = parts.collect::<Vec<_>>().join(" ");
        if let Some(hex_pos) = remainder.find("0x").or_else(|| remainder.find("0X")) {
            let digits: String = remainder[hex_pos + 2..]
                .chars()
                .take_while(|c| c.is_ascii_hexdigit())
                .collect();
            if !digits.is_empty() && digits.len() <= 8 {
                if let Ok(val) = u32::from_str_radix(&digits, 16) {
                    if (val & 0x8000_0000) != 0 || val == 0 {
                        out.entry(val as i32).or_insert_with(|| name.to_string());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_function_table_inheritance_and_slots() {
        let hdr = r#"
            struct GraphicsUnknown_Function_Table
            {
                HRESULT (D3DAPI* QueryInterface)(void* p, const void* riid, void** pp);
                ULONG (D3DAPI* AddRef)(void* p);
                ULONG (D3DAPI* Release)(void* p);
            };
            struct D3D12Object_Function_Table
            {
                GraphicsUnknown_Function_Table UnknownFunction;
                HRESULT (D3DAPI* SetName)(void* p, const wchar_t* name);
            };
            struct D3D12Device_Function_Table
            {
                D3D12Object_Function_Table ObjectFunction;
                UINT (D3DAPI* GetNodeCount)(void* p);
            };
            #define E_DSTORAGE_FILE_TOO_BIG ((HRESULT)0x89240009L)
        "#;
        let idx = GdkHeaderIndex::parse_from_str("synthetic.h", hdr);
        let q = idx.resolve_vtable_slot("ID3D12Device", 0).unwrap();
        assert_eq!(q.method, "QueryInterface");
        let slot3 = idx.resolve_vtable_slot("D3D12Device", 3).unwrap();
        assert_eq!(slot3.method, "SetName");
        assert_eq!(slot3.byte_offset, 24);
        let slot4 = idx.resolve_vtable_offset("D3D12Device", 32).unwrap();
        assert_eq!(slot4.slot, 4);
        assert_eq!(slot4.method, "GetNodeCount");
        assert_eq!(
            idx.resolve_hresult(0x8924_0009u32 as i32).as_deref(),
            Some("E_DSTORAGE_FILE_TOO_BIG")
        );
    }

    #[test]
    fn installed_gdk_261000_d3d12_xs_slots_resolve_accurately() {
        let idx = GdkHeaderIndex::global();
        if idx.gdk_root().is_none() {
            return;
        }
        assert!(idx.table_count() >= 20);
        assert_eq!(
            idx.resolve_vtable_slot("XboxDevice", 57).unwrap().method,
            "DeserializeGraphicsPipelineStateX"
        );
        assert_eq!(
            idx.resolve_vtable_slot("XboxDevice", 67).unwrap().method,
            "DeserializeComputePipelineStateX"
        );
        assert_eq!(
            idx.resolve_vtable_slot("XboxDevice", 70).unwrap().method,
            "CreatePlacedRawShaderResourceViewX"
        );
        assert_eq!(
            idx.resolve_vtable_slot("XboxDevice", 71).unwrap().method,
            "CreatePlacedRawUnorderedAccessViewX"
        );
        assert_eq!(
            idx.resolve_vtable_slot("XboxCommandQueue", 32).unwrap().method,
            "PresentX"
        );
    }
}
