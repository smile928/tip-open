import { useEffect, useRef, useState } from "react";
import { cloudAccount, cloudErrorMessage, cloudUsage, errorMessage, SERVER_DOWN, testProfile } from "../../api";
import {
  PROVIDERS,
  categoryLabel,
  emptyProfile,
  providerById,
  type CloudAccount,
  type CloudUsage,
  type EngineProfile,
  type ProviderCategory,
} from "../../defaults";
import { useNotice } from "../../notice";
import { ChevronIcon, PlusIcon } from "../icons";
import { Keys } from "../keys";
import { Field, Group, Row, Select, Toggle, type PanelProps } from "./rows";

const TARGETS = [
  { value: "zh-CN", label: "简体中文" },
  { value: "en", label: "英语" },
  { value: "ja", label: "日语" },
];

const SOURCES = [{ value: "auto", label: "自动检测" }, ...TARGETS];

const SECTIONS: ReadonlyArray<{ category: ProviderCategory; title: string; hint: string }> = [
  { category: "cloud", title: "云翻译", hint: "订阅后由 Tip 翻译，不用自己申请密钥。每月 10 万字。" },
  { category: "machine", title: "机器翻译", hint: "填写自己的密钥。请求从这台电脑直接发到对应厂商，不经过 Tip 服务器。" },
  { category: "ai", title: "AI 翻译", hint: "OpenAI 兼容接口。填写接口地址、密钥和模型，需要时再加请求头。" },
];

export function TranslateSettings({ config, edit, onManageAccount }: PanelProps & { onManageAccount?: () => void }) {
  const [openId, setOpenId] = useState<string | null>(null);
  const [addMenu, setAddMenu] = useState<ProviderCategory | null>(null);
  const capped = config.profiles.length >= 20;
  const options = config.profiles
    .filter((profile) => profile.provider !== "tip_cloud")
    .map((profile) => ({ value: profile.id, label: profileOption(profile) }));

  function addProfile(provider: string) {
    if (!providerById(provider) || capped) return;
    const profile = emptyProfile(provider);
    edit((current) => ({ ...current, profiles: [...current.profiles, profile] }));
    setOpenId(profile.id);
  }

  function updateProfile(id: string, patch: Partial<EngineProfile>) {
    edit((current) => ({
      ...current,
      profiles: current.profiles.map((item) => (item.id === id ? { ...item, ...patch } : item)),
    }));
  }

  function removeProfile(id: string) {
    edit((current) => ({
      ...current,
      profiles: current.profiles.filter((item) => item.id !== id),
      primaryProfileId: current.primaryProfileId === id ? "" : current.primaryProfileId,
      backupProfileId: current.backupProfileId === id ? "" : current.backupProfileId,
    }));
  }

  return (
    <>
      <Group title="语言">
        <Row label="源语言" htmlFor="source">
          <Select id="source" value={config.sourceLanguage} options={SOURCES} onChange={(sourceLanguage) => edit({ sourceLanguage })} />
        </Row>
        <Row label="目标语言" htmlFor="target">
          <Select id="target" value={config.targetLanguage} options={TARGETS} onChange={(targetLanguage) => edit({ targetLanguage })} />
        </Row>
        <Row
          label="划词后自动翻译"
          htmlFor="auto-translate"
          hint={
            <>
              划词或截图识别到文字就立刻翻译。关掉则只显示原文，再点「翻译」或按 <Keys combo="Ctrl+Enter" />
            </>
          }
        >
          <Toggle
            id="auto-translate"
            checked={config.autoTranslateOnSelection}
            onChange={(autoTranslateOnSelection) => edit({ autoTranslateOnSelection })}
          />
        </Row>
      </Group>

      <Group
        title="使用顺序"
        foot="未选择主引擎时使用基础翻译：本机依次请求 Bing、Google、PONS、Linguee、MyMemory，不经过服务器。稳定与否取决于自身网络环境。选择主引擎后，先请求主引擎，失败再试一次备用引擎。"
      >
        <Row label="主引擎" htmlFor="primary-engine">
          <Select
            id="primary-engine"
            value={config.primaryProfileId}
            options={[{ value: "", label: "基础翻译" }, ...options]}
            onChange={(id) =>
              edit((current) => ({
                ...current,
                primaryProfileId: id,
                backupProfileId: current.backupProfileId === id ? "" : current.backupProfileId,
              }))
            }
          />
        </Row>
        <Row label="备用引擎" htmlFor="backup-engine">
          <Select
            id="backup-engine"
            value={config.backupProfileId}
            options={[{ value: "", label: "无" }, ...options.filter((item) => item.value !== config.primaryProfileId)]}
            onChange={(backupProfileId) => edit({ backupProfileId })}
          />
        </Row>
      </Group>

      {SECTIONS.filter((section) => section.category !== "cloud").map(({ category, title, hint }) => {
        const visible = config.profiles.filter((profile) => providerById(profile.provider)?.category === category);
        return (
          <Group
            key={category}
            title={title}
            foot={hint}
            action={
              <AddProvider
                category={category}
                disabled={capped}
                open={addMenu === category}
                onOpen={(open) => setAddMenu(open ? category : null)}
                onAdd={addProfile}
              />
            }
          >
            {category === "cloud" && <CloudStatus onManageAccount={onManageAccount} />}
            {visible.length === 0 ? (
              <p className="set-empty">还没有{title}配置</p>
            ) : (
              visible.map((profile) => (
                <ProfileRow
                  key={profile.id}
                  profile={profile}
                  sourceLanguage={config.sourceLanguage}
                  targetLanguage={config.targetLanguage}
                  primary={profile.id === config.primaryProfileId}
                  backup={profile.id === config.backupProfileId}
                  open={openId === profile.id}
                  onToggle={() => setOpenId(openId === profile.id ? null : profile.id)}
                  onChange={updateProfile}
                  onRemove={removeProfile}
                />
              ))
            )}
          </Group>
        );
      })}
    </>
  );
}

function AddProvider({
  category,
  disabled,
  open,
  onOpen,
  onAdd,
}: {
  category: ProviderCategory;
  disabled: boolean;
  open: boolean;
  onOpen: (open: boolean) => void;
  onAdd: (provider: string) => void;
}) {
  const rootRef = useRef<HTMLDivElement>(null);
  const choices = PROVIDERS.filter((provider) => provider.category === category);

  useEffect(() => {
    if (!open) return;
    // The menu hangs below the button and can open past the bottom of the scrolling pane.
    rootRef.current?.querySelector('[role="menu"]')?.scrollIntoView({ block: "nearest" });
    const onPointer = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) onOpen(false);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      onOpen(false);
    };
    document.addEventListener("pointerdown", onPointer);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("pointerdown", onPointer);
      document.removeEventListener("keydown", onKey);
    };
  }, [open, onOpen]);

  return (
    <div className="add-provider" ref={rootRef}>
      <button
        type="button"
        className="set-add"
        aria-expanded={open}
        aria-haspopup="menu"
        aria-controls={`${category}-add-menu`}
        disabled={disabled}
        title={disabled ? "最多添加 20 个引擎配置" : undefined}
        onClick={() => onOpen(!open)}
      >
        <PlusIcon size={14} />
        添加
      </button>
      {open && (
        <div id={`${category}-add-menu`} className="add-provider-menu" role="menu">
          {choices.map((provider) => (
            <button
              key={provider.id}
              type="button"
              role="menuitem"
              onClick={() => {
                onOpen(false);
                onAdd(provider.id);
              }}
            >
              {provider.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

function ProfileRow({
  profile,
  sourceLanguage,
  targetLanguage,
  primary,
  backup,
  open,
  onToggle,
  onChange,
  onRemove,
}: {
  profile: EngineProfile;
  sourceLanguage: string;
  targetLanguage: string;
  primary: boolean;
  backup: boolean;
  open: boolean;
  onToggle: () => void;
  onChange: (id: string, patch: Partial<EngineProfile>) => void;
  onRemove: (id: string) => void;
}) {
  const notify = useNotice();
  const [testing, setTesting] = useState(false);
  const provider = providerById(profile.provider);
  const choices = PROVIDERS.filter((item) => item.category === provider?.category);

  async function runTest() {
    setTesting(true);
    try {
      const text = await testProfile(profile, sourceLanguage, targetLanguage);
      notify(text ? `译文：${text}` : "测试完成", "ok");
    } catch (error) {
      notify(errorMessage(error), "err");
    } finally {
      setTesting(false);
    }
  }

  return (
    <div className={open ? "set-profile open" : "set-profile"}>
      <button type="button" className="set-profile-head" aria-expanded={open} onClick={onToggle}>
        <span className="set-profile-name">{profile.name.trim() || "未命名"}</span>
        <span className="chips">
          {primary && <span className="chip accent">主引擎</span>}
          {backup && <span className="chip">备用</span>}
          {provider && profile.name.trim() !== provider.label && <span className="chip">{provider.label}</span>}
        </span>
        <span className="set-chevron">
          <ChevronIcon size={14} />
        </span>
      </button>
      {open && (
        <div className="set-profile-body">
          <Field id={`${profile.id}-name`} label="名称">
            <input
              id={`${profile.id}-name`}
              value={profile.name}
              autoComplete="off"
              spellCheck={false}
              onChange={(event) => onChange(profile.id, { name: event.target.value })}
            />
          </Field>
          <Field id={`${profile.id}-provider`} label="服务">
            <select
              id={`${profile.id}-provider`}
              value={profile.provider}
              onChange={(event) => {
                const next = providerById(event.target.value);
                const name = profile.name === provider?.label && next ? next.label : profile.name;
                onChange(profile.id, { provider: event.target.value, name });
              }}
            >
              {choices.map((item) => (
                <option key={item.id} value={item.id}>
                  {item.label}
                </option>
              ))}
            </select>
          </Field>
          <ProviderFields profile={profile} onChange={onChange} />
          <div className="set-profile-actions">
            <button type="button" onClick={() => void runTest()} disabled={testing}>
              {testing ? "测试中…" : "测试"}
            </button>
            <button type="button" className="danger" onClick={() => onRemove(profile.id)} disabled={testing}>
              删除
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function ProviderFields({
  profile,
  onChange,
}: {
  profile: EngineProfile;
  onChange: (id: string, patch: Partial<EngineProfile>) => void;
}) {
  const set = (patch: Partial<EngineProfile>) => onChange(profile.id, patch);
  const text = (id: string, value: string, onValue: (value: string) => void, placeholder?: string) => (
    <input
      id={id}
      value={value}
      autoComplete="off"
      spellCheck={false}
      placeholder={placeholder}
      onChange={(event) => onValue(event.target.value)}
    />
  );
  const secret = (id: string, value: string, onValue: (value: string) => void) => (
    <input
      id={id}
      type="password"
      value={value}
      autoComplete="off"
      spellCheck={false}
      onChange={(event) => onValue(event.target.value)}
    />
  );

  if (profile.provider === "tip_cloud") {
    return <p className="set-hint">使用上面登录的 Tip 账号，不需要填写密钥</p>;
  }
  if (profile.provider === "baidu") {
    return (
      <>
        <Field id={`${profile.id}-app`} label="App ID">
          {text(`${profile.id}-app`, profile.appId, (appId) => set({ appId }))}
        </Field>
        <Field id={`${profile.id}-key`} label="密钥">
          {secret(`${profile.id}-key`, profile.apiKey, (apiKey) => set({ apiKey }))}
        </Field>
      </>
    );
  }
  if (profile.provider === "tencent") {
    return (
      <>
        <Field id={`${profile.id}-app`} label="SecretId">
          {text(`${profile.id}-app`, profile.appId, (appId) => set({ appId }))}
        </Field>
        <Field id={`${profile.id}-secret`} label="SecretKey">
          {secret(`${profile.id}-secret`, profile.secret, (value) => set({ secret: value }))}
        </Field>
      </>
    );
  }
  if (profile.provider === "microsoft") {
    return (
      <>
        <Field id={`${profile.id}-key`} label="密钥" hint="必填。留空时会提示填写密钥，不会改走其他网页翻译。">
          {secret(`${profile.id}-key`, profile.apiKey, (apiKey) => set({ apiKey }))}
        </Field>
        <Field id={`${profile.id}-region`} label="区域" hint="Azure 门户里显示的区域。全球资源留空。">
          {text(`${profile.id}-region`, profile.region, (region) => set({ region }), "eastasia / global")}
        </Field>
      </>
    );
  }
  if (profile.provider === "deepl") {
    return (
      <>
        <Field id={`${profile.id}-key`} label="密钥">
          {secret(`${profile.id}-key`, profile.apiKey, (apiKey) => set({ apiKey }))}
        </Field>
        <Field id={`${profile.id}-base`} label="接口地址" hint="可不填。免费档和付费档以后会按这个地址请求。">
          {text(`${profile.id}-base`, profile.apiBaseUrl, (apiBaseUrl) => set({ apiBaseUrl }), "https://api-free.deepl.com")}
        </Field>
      </>
    );
  }
  return (
    <>
      <Field id={`${profile.id}-base`} label="接口地址">
        {text(`${profile.id}-base`, profile.apiBaseUrl, (apiBaseUrl) => set({ apiBaseUrl }), "https://api.deepseek.com/v1")}
      </Field>
      <Field id={`${profile.id}-key`} label="API 密钥" hint="本地 Ollama 可以填 ollama">
        {secret(`${profile.id}-key`, profile.apiKey, (apiKey) => set({ apiKey }))}
      </Field>
      <Field id={`${profile.id}-model`} label="模型">
        {text(`${profile.id}-model`, profile.model, (model) => set({ model }), "deepseek-chat")}
      </Field>
      <Field id={`${profile.id}-headers`} label="附加请求头" hint="可不填。每行一条「名称: 值」。">
        <textarea
          id={`${profile.id}-headers`}
          value={profile.extraHeaders}
          spellCheck={false}
          placeholder={"X-Title: Tip"}
          onChange={(event) => set({ extraHeaders: event.target.value })}
        />
      </Field>
    </>
  );
}

/** One line on the account, with a jump to the 账户 tab where sign-in lives. */
function CloudStatus({ onManageAccount }: { onManageAccount?: () => void }) {
  const [account, setAccount] = useState<CloudAccount | null>(null);
  const [usage, setUsage] = useState<CloudUsage | null>(null);
  const [problem, setProblem] = useState("");

  useEffect(() => {
    cloudAccount()
      .then((loaded) => {
        setAccount(loaded);
        if (loaded.signedIn) {
          cloudUsage()
            .then(setUsage)
            .catch((error: unknown) => setProblem(cloudErrorMessage(error)));
        }
      })
      .catch(() => setProblem(SERVER_DOWN));
  }, []);

  return (
    <Row
      label={account ? (account.signedIn ? `已登录 ${usage?.nickname?.trim() || account.email}` : "还没有登录 Tip 账户") : "Tip 账户"}
      hint={
        problem ||
        (!account ? "正在读取…" : !account.signedIn ? "登录并订阅后才能使用 Tip 云翻译。" : "已登录。云翻译只对订阅用户开放，每月 10 万字。")
      }
    >
      {onManageAccount && (
        <button type="button" onClick={onManageAccount}>
          {account?.signedIn ? "管理账户" : "去登录"}
        </button>
      )}
    </Row>
  );
}

function profileOption(profile: EngineProfile): string {
  const provider = providerById(profile.provider);
  const category = provider ? categoryLabel(provider.category) : "翻译";
  return `${profile.name.trim() || "未命名"}（${category}）`;
}
