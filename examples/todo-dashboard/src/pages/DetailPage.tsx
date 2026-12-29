import { useNavigate, useParams } from "react-router-dom";

export function DetailPage() {
  const params = useParams();
  const navigate = useNavigate();

  return (
    <div className="flex flex-col gap-6">
      <div className="card flex flex-col gap-4">
        <h1 className="text-2xl font-bold text-white">
          Task #{params.id ?? "unknown"}
        </h1>
        <p className="text-slate-300">
          Detailed summary view for task ID {params.id ?? "unknown"}. Use this
          route to verify dynamic URL parameters and programmatic navigation
          after porting to Rust.
        </p>
        <div>
          <button
            type="button"
            className="btn-primary"
            onClick={() => navigate("/")}
          >
            Back to Tasks
          </button>
        </div>
      </div>
    </div>
  );
}
