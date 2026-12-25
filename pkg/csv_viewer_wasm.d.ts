/* tslint:disable */
/* eslint-disable */

export class CsvEngine {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Applies a global case-insensitive keyword filter combined with multi-column rules.
     *
     * - `rules_json`: JSON array of `{ col_index, operator, value }`. Rules with empty `value` are ignored.
     * - `logic_mode`: `"OR"` (at least one rule matches) or `"AND"` (default; all rules must match).
     * - Non-empty `global_query` must always match at least one column in addition to the rule group.
     */
    apply_filters(global_query: string, rules_json: string, logic_mode: string): void;
    /**
     * Filters `filtered_indices` case-insensitively across all columns.
     * Passing an empty or whitespace-only query resets the filter to all rows.
     */
    apply_search(query: string): void;
    /**
     * Exports only the currently filtered rows (with header) back to a valid CSV string
     * using the detected delimiter.
     */
    export_filtered_csv(): string;
    /**
     * Returns dataset metadata as a JSON string wrapped in JsValue.
     */
    get_metadata(): any;
    /**
     * Returns a JSON string containing only the rows for the active 1-indexed page
     * along with pagination metadata and total filtered row count.
     */
    get_page(page: number, page_size: number): any;
    /**
     * Parses raw CSV bytes into Wasm memory.
     * Automatically strips UTF-8 BOM and detects delimiter (`,` or `;`) from the first line.
     */
    constructor(raw_bytes: Uint8Array | number[]);
    /**
     * Sorts `filtered_indices` by the given column index.
     * Automatically detects numeric vs text columns from non-empty sampled values.
     * Empty cells always sort to the end regardless of direction.
     */
    sort_by_column(col_index: number, ascending: boolean): void;
}

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_csvengine_free: (a: number, b: number) => void;
    readonly csvengine_apply_filters: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => [number, number];
    readonly csvengine_apply_search: (a: number, b: number, c: number) => void;
    readonly csvengine_export_filtered_csv: (a: number) => [number, number];
    readonly csvengine_get_metadata: (a: number) => any;
    readonly csvengine_get_page: (a: number, b: number, c: number) => any;
    readonly csvengine_new: (a: number, b: number) => [number, number, number];
    readonly csvengine_sort_by_column: (a: number, b: number, c: number) => void;
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
