import { useEffect, useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Loader2, Pencil, Plus, Trash2, Upload } from "lucide-react";
import { useConfirm } from "@/components/ConfirmProvider";
import { ipc, toAppError } from "@/ipc/client";
import type { SkillView } from "@/ipc/contracts";
import { useT } from "@/i18n";
import { cn } from "@/lib/cn";
import {
  SettingsCard,
  SettingsSwitch,
} from "./SettingsCard";

const ACTION_BUTTON =
  "inline-flex h-7 items-center gap-1.5 rounded-md border border-line px-2.5 text-[11.5px] text-ink-2 transition-colors hover:border-line-strong hover:bg-surface-3 hover:text-ink disabled:cursor-default disabled:opacity-50";

const INPUT_CLASS =
  "h-7 rounded-md border border-line bg-surface-2 px-2 font-mono text-[11px] text-ink placeholder:text-ink-3 focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35";

const MAX_NAME = 80;
const MAX_DESCRIPTION = 200;
const MAX_INSTRUCTIONS_BYTES = 64 * 1024;

interface SkillForm {
  id: string | null;
  name: string;
  description: string;
  instructions: string;
}

function tokenCount(text: string): number {
  return Math.ceil(text.length / 4);
}

function bytes(text: string): number {
  return new TextEncoder().encode(text).length;
}

export function SkillsSettings() {
  const t = useT();
  const confirm = useConfirm();
  const [skills, setSkills] = useState<SkillView[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [importing, setImporting] = useState(false);
  const [form, setForm] = useState<SkillForm | null>(null);
  const [formError, setFormError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let alive = true;
    ipc
      .skillsList()
      .then((list) => {
        if (alive) {
          setSkills(list);
          setError(null);
        }
      })
      .catch((cause) => {
        if (alive) setError(toAppError(cause).message);
      })
      .finally(() => {
        if (alive) setLoading(false);
      });
    return () => {
      alive = false;
    };
  }, []);

  const reload = async () => {
    try {
      setSkills(await ipc.skillsList());
      setError(null);
    } catch (cause) {
      setError(toAppError(cause).message);
    }
  };

  const beginCreate = () => {
    setFormError(null);
    setForm({ id: null, name: "", description: "", instructions: "" });
  };

  const beginEdit = (skill: SkillView) => {
    setFormError(null);
    setForm({
      id: skill.id,
      name: skill.name,
      description: skill.description,
      instructions: skill.instructions,
    });
  };

  const toggle = async (skill: SkillView, enabled: boolean) => {
    setSkills((current) =>
      current.map((item) =>
        item.id === skill.id ? { ...item, enabled } : item,
      ),
    );
    try {
      await ipc.skillsSetEnabled(skill.id, enabled);
    } catch (cause) {
      setSkills((current) =>
        current.map((item) =>
          item.id === skill.id ? { ...item, enabled: skill.enabled } : item,
        ),
      );
      setError(toAppError(cause).message);
    }
  };

  const remove = async (skill: SkillView) => {
    const confirmed = await confirm({
      title: t("common.confirmTitle"),
      description: t("settings.skills.deleteConfirm", { name: skill.name }),
      confirmLabel: t("common.delete"),
      destructive: true,
    });
    if (!confirmed) return;
    setBusyId(skill.id);
    try {
      await ipc.skillsDelete(skill.id);
      setSkills((current) => current.filter((item) => item.id !== skill.id));
      if (form?.id === skill.id) setForm(null);
    } catch (cause) {
      setError(toAppError(cause).message);
    } finally {
      setBusyId(null);
    }
  };

  const importSkill = async () => {
    setImporting(true);
    try {
      const picked = await open({
        multiple: false,
        directory: false,
        filters: [{ name: "SKILL.md", extensions: ["md"] }],
      });
      if (typeof picked !== "string") return;
      await ipc.skillsImport(picked);
      await reload();
    } catch (cause) {
      setError(toAppError(cause).message);
    } finally {
      setImporting(false);
    }
  };

  const save = async () => {
    if (!form) return;
    const name = form.name.trim();
    const description = form.description.trim();
    if (!name || name.length > MAX_NAME) {
      setFormError(t("settings.skills.error.name"));
      return;
    }
    if (description.length > MAX_DESCRIPTION) {
      setFormError(t("settings.skills.error.description"));
      return;
    }
    if (bytes(form.instructions) > MAX_INSTRUCTIONS_BYTES) {
      setFormError(t("settings.skills.error.instructions"));
      return;
    }
    setSaving(true);
    setFormError(null);
    try {
      await ipc.skillsSave({
        id: form.id ?? undefined,
        name,
        description,
        instructions: form.instructions,
      });
      setForm(null);
      await reload();
    } catch (cause) {
      setFormError(toAppError(cause).message);
    } finally {
      setSaving(false);
    }
  };

  const formTokens = useMemo(
    () => tokenCount(form?.instructions ?? ""),
    [form?.instructions],
  );

  return (
    <div className="space-y-5" data-skills>
      <SettingsCard label={t("settings.skills.title")}>
        <div className="flex flex-wrap items-start justify-between gap-4 border-b border-line py-3.5">
          <div className="min-w-0 flex-1">
            <div className="text-[12.5px] text-ink">
              {t("settings.skills.title")}
            </div>
            <div className="mt-0.5 text-[11.5px] leading-relaxed text-ink-3">
              {t("settings.skills.desc")}
            </div>
            <div className="mt-1 text-[11px] leading-relaxed text-ink-3">
              {t("settings.skills.projectHint")}
            </div>
          </div>
          <div className="flex shrink-0 flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={beginCreate}
              className={ACTION_BUTTON}
            >
              <Plus size={11} strokeWidth={1.9} />
              {t("settings.skills.create")}
            </button>
            <button
              type="button"
              onClick={() => void importSkill()}
              disabled={importing}
              className={ACTION_BUTTON}
            >
              {importing ? (
                <Loader2 size={11} className="animate-spin motion-reduce:animate-none" />
              ) : (
                <Upload size={11} strokeWidth={1.9} />
              )}
              {importing
                ? t("settings.skills.importing")
                : t("settings.skills.import")}
            </button>
          </div>
        </div>

        {error ? (
          <p className="border-b border-line py-2 text-[11px] text-[#F87171]">
            {error}
          </p>
        ) : null}

        {loading ? (
          <div className="py-4 text-[11.5px] text-ink-3">
            {t("settings.skills.loading")}
          </div>
        ) : skills.length === 0 ? (
          <div className="py-4 text-[11.5px] text-ink-3">
            {t("settings.skills.empty")}
          </div>
        ) : (
          skills.map((skill) => (
            <div
              key={skill.id}
              data-skill-row={skill.id}
              className="flex items-start justify-between gap-4 border-b border-line py-3 last:border-b-0"
            >
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="truncate text-[12.5px] text-ink">
                    {skill.name}
                  </span>
                  <span
                    className="rounded border px-1.5 py-px font-mono text-[9.5px]"
                    style={
                      skill.source === "project"
                        ? {
                            backgroundColor: "rgba(56, 189, 248, 0.12)",
                            borderColor: "rgba(125, 211, 252, 0.22)",
                            color: "#8ACFEF",
                          }
                        : {
                            backgroundColor: "rgba(139, 92, 246, 0.14)",
                            borderColor: "rgba(167, 139, 250, 0.24)",
                            color: "#B7A4F7",
                          }
                    }
                  >
                    {t(
                      skill.source === "project"
                        ? "settings.skills.source.project"
                        : "settings.skills.source.global",
                    )}
                  </span>
                  <span className="font-mono text-[10px] text-ink-3">
                    {t("settings.skills.tokens", { n: skill.tokens })}
                  </span>
                </div>
                <div className="mt-1 text-[11.5px] leading-snug text-ink-3">
                  {skill.description}
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-1.5 pt-0.5">
                {skill.source === "global" ? (
                  <>
                    <button
                      type="button"
                      onClick={() => beginEdit(skill)}
                      className={cn(ACTION_BUTTON, "h-6 px-2 text-[11px]")}
                    >
                      <Pencil size={10} strokeWidth={1.9} />
                      {t("settings.skills.edit")}
                    </button>
                    <button
                      type="button"
                      disabled={busyId === skill.id}
                      onClick={() => void remove(skill)}
                      aria-label={t("settings.skills.delete")}
                      className={cn(
                        ACTION_BUTTON,
                        "h-6 px-2 text-[11px] text-[#F87171] hover:text-[#FCA5A5]",
                      )}
                    >
                      <Trash2 size={10} strokeWidth={1.9} />
                      {t("settings.skills.delete")}
                    </button>
                  </>
                ) : null}
                <SettingsSwitch
                  checked={skill.enabled}
                  onChange={(value) => void toggle(skill, value)}
                  label={t("settings.skills.enableAria", { name: skill.name })}
                />
              </div>
            </div>
          ))
        )}
      </SettingsCard>

      {form ? (
        <SettingsCard
          label={
            form.id
              ? t("settings.skills.editTitle")
              : t("settings.skills.createTitle")
          }
        >
          <div className="space-y-3 py-3">
            <label className="block">
              <span className="text-[11px] text-ink-3">
                {t("settings.skills.name")}
              </span>
              <input
                value={form.name}
                maxLength={MAX_NAME}
                placeholder={t("settings.skills.namePlaceholder")}
                onChange={(event) =>
                  setForm({ ...form, name: event.target.value })
                }
                className={cn(
                  INPUT_CLASS,
                  "mt-1 h-8 w-full font-sans text-[12px]",
                )}
              />
            </label>
            <label className="block">
              <span className="text-[11px] text-ink-3">
                {t("settings.skills.description")}
              </span>
              <input
                value={form.description}
                maxLength={MAX_DESCRIPTION}
                placeholder={t("settings.skills.descriptionPlaceholder")}
                onChange={(event) =>
                  setForm({ ...form, description: event.target.value })
                }
                className={cn(
                  INPUT_CLASS,
                  "mt-1 h-8 w-full font-sans text-[12px]",
                )}
              />
            </label>
            <label className="block">
              <span className="text-[11px] text-ink-3">
                {t("settings.skills.instructions")}
              </span>
              <textarea
                rows={8}
                value={form.instructions}
                placeholder={t("settings.skills.instructionsPlaceholder")}
                onChange={(event) =>
                  setForm({ ...form, instructions: event.target.value })
                }
                className="mt-1 block w-full resize-y rounded-md border border-line bg-surface-2 px-2.5 py-2 font-mono text-[11px] leading-relaxed text-ink placeholder:text-ink-3 focus:border-line-strong focus:outline-none focus-visible:ring-1 focus-visible:ring-accent/35"
              />
            </label>
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0">
                <span className="font-mono text-[10.5px] text-ink-3">
                  {t("settings.skills.tokens", { n: formTokens })}
                </span>
                {formError ? (
                  <p className="mt-1 text-[11px] text-[#F87171]">{formError}</p>
                ) : null}
              </div>
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  onClick={() => {
                    setForm(null);
                    setFormError(null);
                  }}
                  className={cn(ACTION_BUTTON, "border-transparent")}
                >
                  {t("settings.skills.cancel")}
                </button>
                <button
                  type="button"
                  disabled={saving}
                  onClick={() => void save()}
                  className={cn(ACTION_BUTTON, "border-accent/40 text-ink")}
                >
                  {saving
                    ? t("settings.skills.saving")
                    : t("settings.skills.save")}
                </button>
              </div>
            </div>
          </div>
        </SettingsCard>
      ) : null}
    </div>
  );
}
