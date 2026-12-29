import { Link } from "react-router-dom";
import type { Todo } from "../types";

export interface TodoItemProps {
  todo: Todo;
  onToggle: (id: number) => void;
  onDelete: (id: number) => void;
}

export function TodoItem({ todo, onToggle, onDelete }: TodoItemProps) {
  const titleClass = todo.completed
    ? "line-through text-slate-400 font-medium"
    : "text-slate-100 font-medium";

  const badgeClass =
    todo.priority === "high"
      ? "px-2 py-1 text-xs rounded bg-red-900 text-red-200"
      : todo.priority === "low"
        ? "px-2 py-1 text-xs rounded bg-slate-700 text-slate-300"
        : "px-2 py-1 text-xs rounded bg-amber-900 text-amber-200";

  return (
    <div className="flex items-center justify-between p-4 bg-slate-800 rounded-lg border border-slate-700">
      <div className="flex items-center gap-3">
        <button
          type="button"
          onClick={() => onToggle(todo.id)}
          className="px-2 py-1 rounded border border-slate-600 text-xs text-slate-200 bg-slate-700"
        >
          {todo.completed ? "Done" : "Mark"}
        </button>
        <Link to={`/todo/${todo.id}`} className={titleClass}>
          {todo.title}
        </Link>
      </div>
      <div className="flex items-center gap-3">
        <span className={badgeClass}>{todo.priority}</span>
        <button
          type="button"
          onClick={() => onDelete(todo.id)}
          className="px-3 py-1 rounded text-xs font-medium bg-slate-700 text-red-300 border border-slate-600"
        >
          Delete
        </button>
      </div>
    </div>
  );
}
