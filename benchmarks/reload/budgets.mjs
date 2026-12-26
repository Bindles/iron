// Reload bar budgets in milliseconds. `measure.mjs` records these in every
// result and `gate.mjs` enforces them. They must match the reload rows of
// PERFORMANCE_BUDGET.md; the gate fails when the document and this table drift.
export const BUDGETS = {
  detect_ms: 40,
  rebuild_ms: 200,
  swap_warm_first_request_ms: 10,
  paint_ms: 20,
  total_ms: 270,
};

export const BUDGETED_STAGES = [
  "detect_ms",
  "rebuild_ms",
  "swap_warm_first_request_ms",
  "paint_ms",
  "total_ms",
];

export const STAGE_LABELS = {
  detect_ms: "Detect the save",
  rebuild_ms: "Rebuild",
  swap_warm_first_request_ms: "Swap, warm, first request",
  paint_ms: "Paint the change",
  total_ms: "Total",
};

// Row labels in the "What is measured" table of PERFORMANCE_BUDGET.md.
export const STAGE_DOC_ROWS = {
  detect_ms: "Reload detect save",
  rebuild_ms: "Reload rebuild",
  swap_warm_first_request_ms: "Reload swap, warm, first request",
  paint_ms: "Reload paint",
};
