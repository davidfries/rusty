import { useState } from "react";
import type { TodoStats } from "../types";

const SAMPLE_STATS: TodoStats = {
  total: 3,
  completed: 1,
  active: 2,
};

export function StatsPage() {
  const [checksRun, setChecksRun] = useState<number>(1);
  const [note, setNote] = useState<string>("All core routes verified.");
  const savedTheme = window.localStorage.getItem("rusty_theme") ?? "slate";

  // @rusty-native: replace with platform preferences store in native builds
  function handleRecordCheck() {
    setChecksRun(checksRun + 1);
  }

  return (
    <div className="flex flex-col gap-6">
      <div>
        <h1 className="text-2xl font-bold text-white">Stats</h1>
        <p className="text-sm text-slate-400">
          Snapshot metrics and local runtime diagnostics.
        </p>
      </div>

      <div className="grid grid-cols-3 gap-4">
        <div className="card">
          <p className="text-xs text-slate-400">Total Tasks</p>
          <p className="text-2xl font-bold text-white">{SAMPLE_STATS.total}</p>
        </div>
        <div className="card">
          <p className="text-xs text-slate-400">Completed</p>
          <p className="text-2xl font-bold text-green-400">
            {SAMPLE_STATS.completed}
          </p>
        </div>
        <div className="card">
          <p className="text-xs text-slate-400">Active</p>
          <p className="text-2xl font-bold text-sky-400">
            {SAMPLE_STATS.active}
          </p>
        </div>
      </div>

      <div className="card flex flex-col gap-4">
        <div className="flex items-center justify-between">
          <span className="text-slate-300">
            Checks recorded: <strong className="text-white">{checksRun}</strong>
          </span>
          <button
            type="button"
            className="btn-primary"
            onClick={handleRecordCheck}
          >
            Record Check
          </button>
        </div>

        <p className="text-sm text-slate-400">
          Preferred theme from browser storage:{" "}
          <span className="text-slate-200 font-medium">{savedTheme}</span>
        </p>

        <input
          type="text"
          value={note}
          onChange={(e) => setNote(e.target.value)}
          placeholder="Add a status note..."
          className="px-4 py-2 rounded-lg bg-slate-900 border border-slate-700 text-white"
        />
      </div>
    </div>
  );
}
