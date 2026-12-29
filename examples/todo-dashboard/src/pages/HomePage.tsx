import { useEffect, useMemo, useRef, useState } from "react";
import type { FormEvent } from "react";
import { TodoItem } from "../components/TodoItem";
import type { Todo } from "../types";

const INITIAL_TODOS: Todo[] = [
  {
    id: 1,
    title: "Review React component architecture",
    completed: true,
    priority: "high",
  },
  {
    id: 2,
    title: "Map Tailwind utilities to native styles",
    completed: false,
    priority: "high",
  },
  {
    id: 3,
    title: "Verify cross-platform routing flow",
    completed: false,
    priority: "medium",
  },
];

interface RemoteTodo {
  id: number;
  title: string;
  completed: boolean;
}

export function HomePage() {
  const [todos, setTodos] = useState<Todo[]>(INITIAL_TODOS);
  const [newTitle, setNewTitle] = useState<string>("");
  const [filter, setFilter] = useState<string>("all");
  const [loading, setLoading] = useState<boolean>(false);
  const [statusMsg, setStatusMsg] = useState<string>("");
  const nextId = useRef<number>(4);

  useEffect(() => {
    let active = true;

    async function loadRemoteTodos() {
      setLoading(true);
      try {
        const response = await fetch(
          "https://jsonplaceholder.typicode.com/todos?_limit=3",
        );
        if (!response.ok) {
          throw new Error(`Request failed with status ${response.status}`);
        }
        const remote = (await response.json()) as RemoteTodo[];
        if (active && remote.length > 0) {
          setStatusMsg(`Synced ${remote.length} sample tasks from API.`);
        }
      } catch {
        if (active) {
          setStatusMsg("Offline mode: showing starter tasks.");
        }
      } finally {
        if (active) {
          setLoading(false);
        }
      }
    }

    void loadRemoteTodos();

    return () => {
      active = false;
    };
  }, []);

  const filteredTodos = useMemo(() => {
    if (filter === "active") {
      return todos.filter((todo) => !todo.completed);
    }
    if (filter === "completed") {
      return todos.filter((todo) => todo.completed);
    }
    return todos;
  }, [todos, filter]);

  const remainingCount = useMemo(() => {
    return todos.filter((todo) => !todo.completed).length;
  }, [todos]);

  function handleAdd(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = newTitle.trim();
    if (!trimmed) {
      return;
    }
    const created: Todo = {
      id: nextId.current,
      title: trimmed,
      completed: false,
      priority: "medium",
    };
    nextId.current += 1;
    setTodos([...todos, created]);
    setNewTitle("");
  }

  function handleToggle(id: number) {
    setTodos(
      todos.map((todo) =>
        todo.id === id ? { ...todo, completed: !todo.completed } : todo,
      ),
    );
  }

  function handleDelete(id: number) {
    setTodos(todos.filter((todo) => todo.id !== id));
  }

  return (
    <div className="flex flex-col gap-6">
      <div className="flex items-center justify-between">
        <div>
          <h1 className="text-2xl font-bold text-white">Tasks</h1>
          <p className="text-sm text-slate-400">
            Track dashboard work items and native porting checks.
          </p>
        </div>
        <div className="card text-sm">
          <span style={{ color: "#38bdf8", fontWeight: 700 }}>
            {remainingCount}
          </span>{" "}
          <span className="text-slate-300">remaining</span>
        </div>
      </div>

      <form onSubmit={handleAdd} className="flex items-center gap-3">
        <input
          type="text"
          value={newTitle}
          onChange={(e) => setNewTitle(e.target.value)}
          placeholder="Add a new task..."
          className="flex-1 px-4 py-2 rounded-lg bg-slate-800 border border-slate-700 text-white"
        />
        <button type="submit" className="btn-primary">
          Add Task
        </button>
      </form>

      <div className="flex items-center gap-2">
        <button
          type="button"
          onClick={() => setFilter("all")}
          className={
            filter === "all"
              ? "px-3 py-1 rounded bg-blue-600 text-white text-sm font-medium"
              : "px-3 py-1 rounded bg-slate-800 text-slate-300 text-sm border border-slate-700"
          }
        >
          All
        </button>
        <button
          type="button"
          onClick={() => setFilter("active")}
          className={
            filter === "active"
              ? "px-3 py-1 rounded bg-blue-600 text-white text-sm font-medium"
              : "px-3 py-1 rounded bg-slate-800 text-slate-300 text-sm border border-slate-700"
          }
        >
          Active
        </button>
        <button
          type="button"
          onClick={() => setFilter("completed")}
          className={
            filter === "completed"
              ? "px-3 py-1 rounded bg-blue-600 text-white text-sm font-medium"
              : "px-3 py-1 rounded bg-slate-800 text-slate-300 text-sm border border-slate-700"
          }
        >
          Completed
        </button>
      </div>

      {filteredTodos.length === 0 ? (
        <div className="card text-center text-slate-400">
          No tasks match the current filter.
        </div>
      ) : (
        <div className="flex flex-col gap-3">
          {filteredTodos.map((todo) => (
            <TodoItem
              key={todo.id}
              todo={todo}
              onToggle={handleToggle}
              onDelete={handleDelete}
            />
          ))}
        </div>
      )}

      <footer className="text-xs text-slate-400 border-t border-slate-800 pt-3">
        {loading ? "Syncing tasks..." : statusMsg}
      </footer>
    </div>
  );
}
