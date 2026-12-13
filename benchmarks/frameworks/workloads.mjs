// Single source of truth for the five scoreboard workloads.
//
// The orchestrator and the separate load process import this file. Change a
// count or rate here and both sides use the same value.

export const WORKLOADS = {
  browse: { method: "GET", path: "/posts", expected: 200, rate: 400, count: 100 },
  read: { method: "GET", path: "/posts/7", expected: 200, rate: 400, count: 100 },
  write: { method: "POST", path: "/posts", expected: 303, rate: 100, count: 80 },
  "sign-in": { method: "POST", path: "/sign-in", expected: 303, rate: 20, count: 60 },
  upload: { method: "POST", path: "/uploads", expected: 303, rate: 8, count: 40 },
};

export const WORKLOAD_NAMES = Object.keys(WORKLOADS);
export const LOAD_COUNTS = Object.fromEntries(
  WORKLOAD_NAMES.map((name) => [name, WORKLOADS[name].count]),
);
export const LOAD_RATES = Object.fromEntries(
  WORKLOAD_NAMES.map((name) => [name, WORKLOADS[name].rate]),
);
