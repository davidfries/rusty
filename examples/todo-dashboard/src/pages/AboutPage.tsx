export function AboutPage() {
  return (
    <div className="card flex flex-col gap-4">
      <h1 className="text-2xl font-bold text-white">About Todo Dashboard</h1>
      <p className="text-slate-300">
        Todo Dashboard is a sample React and TypeScript application built to
        demonstrate how the rusty framework parses components, hooks, CSS,
        Tailwind utility classes, React Router navigation, and async fetch calls
        into a cross-platform native Rust application.
      </p>
      <p className="text-sm text-slate-400">
        It uses only standard React APIs, React Router, Tailwind utility
        classes, custom CSS rules, and inline style objects with no external UI
        component libraries.
      </p>
    </div>
  );
}
