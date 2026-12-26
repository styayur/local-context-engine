import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Translator } from "../i18n";
import type { IndexStatus } from "../lib/types";

interface Change {
  change: "observed" | "updated" | "no_longer_observed";
  entity?: { id: string; path?: string; name: string };
  id?: string;
}

interface Observation {
  observed_ms: number;
  coverage: { truncated: boolean; unreadable: number };
  next_offset: number | null;
  results: Change[];
}

export function ChangesPanel({ t, query, roots, index }: {
  t: Translator;
  query: string;
  roots: number;
  index: IndexStatus | null;
}) {
  const [base, setBase] = useState<number | null>(null);
  const [delta, setDelta] = useState<Observation | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  async function observe(reset: boolean) {
    const start = reset || base === null;
    setPending(true);
    setError("");
    setDelta(null);
    try {
      const next = await invoke<Observation>("machine_context", start ? {
        method: "search", args: { kind: "workspace", limit: 1 },
      } : {
        method: "get_changes_since", args: { since: base, limit: 100, budget_tokens: 65536 },
      });
      if (next.coverage.truncated || next.coverage.unreadable) {
        setError("aura.partial");
        setBase(null);
      } else {
        if (!start) setDelta(next);
        setBase(next.observed_ms);
      }
    } catch (reason) {
      setError(reason === "expired-cursor" ? "aura.expired" : "aura.fail");
      setBase(null);
    } finally {
      setPending(false);
    }
  }
  const rows = delta?.results.filter(row =>
    (row.entity?.id ?? row.id ?? "").toLowerCase().includes(query.trim().toLowerCase()));
  return <section className="aura-context">
    <div className="aura-line">
      {t("aura.scope", { n: roots })} · {index ? t("aura.resources", {
        entries: index.entries.toLocaleString(), mb: (index.memoryBytes / 1048576).toFixed(1),
      }) : t("aura.unknown")}
      {index && <> · {index.backend} · {t(index.ready ? "aura.ready" : "aura.unbuilt")}</>}
    </div>
    <div className="aura-toolbar">
      <button type="button" className="lce-chip" disabled={pending || !roots}
        onClick={() => void observe(false)}>
        {t(pending ? "aura.busy" : base === null ? "aura.start" : "aura.compare")}
      </button>
      {base !== null && <time>{new Date(base).toLocaleTimeString()}</time>}
      {base !== null && <button type="button" className="lce-chip" disabled={pending}
        onClick={() => void observe(true)}>{t("aura.reset")}</button>}
    </div>
    <details className="aura-guide" open={!roots}>
      <summary>ⓘ {t("aura.boundaries")}</summary>
      <p>{t("aura.session")}</p>
      <p>{t("aura.connection")} <code>anamaaura-mcp.exe</code></p>
    </details>
    <div role="status">
      {error && <p>{t(error)}</p>}
      {delta && delta.next_offset !== null && <p>{t("aura.capped")}</p>}
      {delta && !rows?.length && <p>{t("aura.noChanges")}</p>}
    </div>
    {rows?.map(row => <div className="aura-result" key={row.entity?.id ?? row.id}>
      <strong>{t("aura." + row.change)}</strong>
      <div>{row.entity?.path ?? row.entity?.name ?? row.id}</div>
    </div>)}
  </section>;
}
