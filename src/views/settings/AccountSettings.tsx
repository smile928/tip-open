import {
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type TransitionEvent,
} from "react";
import { createPortal } from "react-dom";
import {
  cloudAccount,
  cloudPlans,
  cloudAvatar,
  cloudChangePassword,
  cloudDeleteAccount,
  cloudPasswordLogin,
  cloudSmsCaptcha,
  cloudPasswordReset,
  cloudPhoneRegister,
  cloudSmsSend,
  cloudSignOut,
  cloudUpdateAvatar,
  cloudUpdateProfile,
  cloudErrorMessage,
  cloudUsage,
  errorMessage,
  openReleaseLink,
  syncExportKey,
  syncImportKey,
  syncRemoveDevice,
  syncStatus,
  type SyncStatus,
  isServerDown,
  SERVER_DOWN,
  type SmsChallenge,
} from "../../api";
import { useNotice } from "../../notice";
import {
  TIP_SITE,
  type CloudAccount,
  type CloudUsage,
} from "../../defaults";
import { AppIcon } from "../../brand";
import { CloseIcon } from "../icons";
import { LegalSheet } from "./legal";
import { Field, Group, Row, type PanelProps } from "./rows";

/** Open: the page fades in, then its content rises; close: content leaves, then the page fades. */
const LOGIN_OUT_MS = 120;
const LOGIN_FADE_MS = 200;

function guestSerial() {
  const key = "tip.guest-no";
  const saved = sessionStorage.getItem(key);
  if (saved) return saved;
  const next = String(1000 + Math.floor(Math.random() * 9000));
  sessionStorage.setItem(key, next);
  return next;
}

function waitSeconds(error: unknown) {
  const found = cloudErrorMessage(error).match(/(\d+)\s*秒/);
  return found ? Number(found[1]) : 0;
}

const LAST_PHONE = "tip.lastPhone";

function lastPhone() {
  try {
    const saved = localStorage.getItem(LAST_PHONE) || "";
    return /^\d{11}$/.test(saved) ? saved : "";
  } catch {
    return "";
  }
}

function rememberPhone(value: string) {
  const digits = value.replace(/\D/g, "");
  if (!/^\d{11}$/.test(digits)) return;
  try {
    localStorage.setItem(LAST_PHONE, digits);
  } catch {
    /* 隐私模式写不进去时，这次登录仍然可用。 */
  }
}

/** Last avatar data URL. The account page unmounts on every tab change, so the picture has to survive that. */
let shownAvatar = "";

/** Last device list. Tab changes unmount the account page, so the next visit would otherwise blank the list until the server answers. */
const SYNC_CACHE_KEY = "tip.sync.status";
let cachedSync: SyncStatus | null = null;

function readSyncCache(): SyncStatus | null {
  if (cachedSync) return cachedSync;
  try {
    const raw = localStorage.getItem(SYNC_CACHE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as SyncStatus;
    if (!parsed || !Array.isArray(parsed.devices)) return null;
    cachedSync = parsed;
    return parsed;
  } catch {
    return null;
  }
}

function keepSync(status: SyncStatus) {
  cachedSync = status;
  try {
    localStorage.setItem(SYNC_CACHE_KEY, JSON.stringify(status));
  } catch {
    // A full disk should not block the list that is already on screen.
  }
}

function clearSyncCache() {
  cachedSync = null;
  try {
    localStorage.removeItem(SYNC_CACHE_KEY);
  } catch {
    // The in-memory copy is already gone.
  }
}

/** Last signed-in card. The account page remounts on every tab change and would otherwise paint the login button first. */
const ACCOUNT_CACHE_KEY = "tip.account.card";
let cachedAccount: { account: CloudAccount; usage: CloudUsage | null } | null = null;

function readAccountCache(): { account: CloudAccount; usage: CloudUsage | null } | null {
  if (cachedAccount) return cachedAccount;
  try {
    const raw = localStorage.getItem(ACCOUNT_CACHE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as { account?: CloudAccount; usage?: CloudUsage | null };
    if (!parsed?.account || typeof parsed.account.signedIn !== "boolean") return null;
    cachedAccount = { account: parsed.account, usage: parsed.usage ?? null };
    return cachedAccount;
  } catch {
    return null;
  }
}

function keepAccountCache(account: CloudAccount, usage: CloudUsage | null) {
  cachedAccount = { account, usage };
  try {
    localStorage.setItem(ACCOUNT_CACHE_KEY, JSON.stringify(cachedAccount));
  } catch {
    // The card on screen is enough if storage is full.
  }
}

function clearAccountCache() {
  cachedAccount = null;
  try {
    localStorage.removeItem(ACCOUNT_CACHE_KEY);
  } catch {
    // The in-memory copy is already gone.
  }
}

function keepAvatar(image: string) {
  shownAvatar = image;
}

/** Survives leaving the account page, so a login request opens the sheet once. */
let seenLoginTicket = 0;

/** 账户: sign-in, quota, membership, and account security. The session lives in Rust (account.json). */
export function AccountSettings({
  plansTicket = 0,
  loginTicket = 0,
}: PanelProps & { plansTicket?: number; loginTicket?: number }) {
  const notify = useNotice();
  const remembered = readAccountCache();
  const [account, setAccount] = useState<CloudAccount | null>(remembered?.account ?? null);
  const [usage, setUsage] = useState<CloudUsage | null>(remembered?.usage ?? null);
  const [loading, setLoading] = useState(!remembered);
  // Set when the account or the server could not be reached; cleared by a later success.
  const [down, setDown] = useState(false);
  const [promoFree, setPromoFree] = useState(true);

  async function refreshUsage(base?: CloudAccount) {
    const owner = base ?? account;
    try {
      const next = await cloudUsage();
      setUsage(next);
      setDown(false);
      if (owner) keepAccountCache(owner, next);
    } catch (error) {
      const message = errorMessage(error);
      if (isServerDown(message)) {
        // Keep the last numbers and the session; the server is just away.
        setDown(true);
        return;
      }
      setUsage(null);
      notify(message, "err");
      // An expired session signs out in Rust; show the form again.
      try {
        const fresh = await cloudAccount();
        setAccount(fresh);
        keepAccountCache(fresh, null);
        if (!fresh.signedIn) clearSyncCache();
      } catch {
        setDown(true);
      }
    }
  }

  async function load() {
    if (!readAccountCache()) setLoading(true);
    try {
      const loaded = await cloudAccount();
      setAccount(loaded);
      setDown(false);
      if (loaded.signedIn) {
        await refreshUsage(loaded);
      } else {
        setUsage(null);
        keepAccountCache(loaded, null);
        clearSyncCache();
      }
      void cloudPlans()
        .then((plans) => setPromoFree(plans.promoFree !== false))
        .catch(() => undefined);
    } catch (error) {
      console.warn("[tip] account load failed", error);
      setDown(true);
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
  }, []);

  useEffect(() => {
    if (down) notify(SERVER_DOWN, "err");
  }, [down, notify]);

  const signedIn = Boolean(account?.signedIn);
  const [changeTicket, setChangeTicket] = useState(0);
  return (
    <>
      <ProfileCard
        account={account}
        usage={usage}
        loading={loading}
        down={down}
        onRetry={() => void load()}
        boundPhone={usage?.phone || ""}
        changeTicket={changeTicket}
        promoFree={promoFree}
        plansTicket={plansTicket}
        loginTicket={loginTicket}
        onUsage={setUsage}
        onSignedIn={(next) => {
          setAccount(next);
          keepAccountCache(next, usage);
          notify("登录成功", "ok");
          void refreshUsage(next);
        }}
      />
      {!signedIn && !loading && <PlanCompare promoFree={promoFree} />}
      {signedIn && <SyncGroup />}
      {signedIn && (
        <SecurityGroup
          onChangePassword={() => setChangeTicket((ticket) => ticket + 1)}
          onSignedOut={(next) => {
            keepAvatar("");
            clearAccountCache();
            clearSyncCache();
            setAccount(next);
            setUsage(null);
            notify("已退出登录", "info");
          }}
        />
      )}
    </>
  );
}

function DefaultAvatar() {
  return (
    <svg viewBox="0 0 64 64" aria-hidden="true">
      <rect width="64" height="64" rx="32" fill="#2c2925" />
      <path
        d="M32 11.5c1.7 0 2.6 1.8 1.8 3.2-.5-1.1-1.3-1.3-1.8-.3-.5-.9-1.3-.8-1.8.3-.8-1.4.1-3.2 1.8-3.2z"
        fill="#1c140e"
      />
      <circle cx="32" cy="24" r="8.2" fill="#f6f1e6" />
      <path
        d="M23.6 22.2c.2-3.4 2.6-5.6 5.4-5.8"
        fill="none"
        stroke="#1c140e"
        strokeWidth="1.3"
        strokeLinecap="round"
      />
      <path
        d="M40.4 22.2c-.2-3.4-2.6-5.6-5.4-5.8"
        fill="none"
        stroke="#1c140e"
        strokeWidth="1.3"
        strokeLinecap="round"
      />
      <path
        d="M19.2 51c1.6-10 7-14.6 12.8-14.6S43.2 41 44.8 51c-3.8 3.6-8.2 5.4-12.8 5.4S23 54.6 19.2 51z"
        fill="#f6f1e6"
      />
      <path
        d="M24 45.2c2.4 1.6 4.6 1.5 6.6-.2 1.8 2.2 5.2 2.4 7.6.1 2.2 1.6 4.8 1.4 6.8-.4"
        fill="none"
        stroke="#2c2925"
        strokeWidth="1.15"
        strokeLinecap="round"
      />
    </svg>
  );
}

function ProfileCard({
  account,
  usage,
  loading,
  down,
  onRetry,
  onSignedIn,
  onUsage,
  boundPhone,
  changeTicket,
  promoFree,
  plansTicket,
  loginTicket,
}: {
  account: CloudAccount | null;
  usage: CloudUsage | null;
  loading: boolean;
  down: boolean;
  onRetry: () => void;
  onSignedIn: (next: CloudAccount) => void;
  onUsage: (next: CloudUsage) => void;
  boundPhone: string;
  changeTicket: number;
  promoFree: boolean;
  plansTicket: number;
  loginTicket: number;
}) {
  const notify = useNotice();
  const signedIn = Boolean(account?.signedIn);
  const [guest] = useState(guestSerial);
  const hostRef = useRef<HTMLElement | null>(null);
  const [open, setOpen] = useState(false);
  const [grown, setGrown] = useState(false);
  const [settled, setSettled] = useState(false);
  const [legal, setLegal] = useState<"terms" | "privacy" | null>(null);
  const [agreed, setAgreed] = useState(false);
  const [agreeHint, setAgreeHint] = useState(false);
  const [mode, setMode] = useState<"login" | "register" | "reset" | "change">("login");
  const [phone, setPhone] = useState(lastPhone);
  const [phoneGuard, setPhoneGuard] = useState(true);
  const [code, setCode] = useState("");
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [phoneHint, setPhoneHint] = useState("");
  const [codeHint, setCodeHint] = useState("");
  const [passwordHint, setPasswordHint] = useState("");
  const [profileOpen, setProfileOpen] = useState(false);
  const [plansOpen, setPlansOpen] = useState(false);
  const seenPlans = useRef(0);
  useEffect(() => {
    if (plansTicket > seenPlans.current) {
      seenPlans.current = plansTicket;
      setPlansOpen(true);
    }
  }, [plansTicket]);
  const [nickname, setNickname] = useState("");
  const [avatar, setAvatar] = useState(shownAvatar);
  function showAvatar(image: string) {
    keepAvatar(image);
    setAvatar(image);
  }
  const [wait, setWait] = useState(0);
  const [busy, setBusy] = useState(false);
  const [challenge, setChallenge] = useState<SmsChallenge | null>(null);
  const [captchaText, setCaptchaText] = useState("");
  const [captchaOpen, setCaptchaOpen] = useState(false);
  const seenChange = useRef(0);
  const pro = usage?.plan === "pro";
  const name = signedIn
    ? usage?.nickname?.trim() || account?.email || "访客"
    : loading
      ? "正在读取账户…"
      : `访客${guest}`;

  useEffect(() => {
    if (shownAvatar) return;
    let alive = true;
    cloudAvatar()
      .then((image) => {
        if (alive && image) showAvatar(image);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    // `account` is null while the saved session is still being read. Don't wipe the picture during that gap.
    if (!account) return;
    if (!signedIn || (usage && !usage.hasAvatar)) {
      showAvatar("");
      return;
    }
    if (!usage?.hasAvatar || shownAvatar) return;
    let alive = true;
    cloudAvatar()
      .then((image) => {
        if (alive) showAvatar(image);
      })
      .catch(() => {
        if (alive) showAvatar("");
      });
    return () => {
      alive = false;
    };
  }, [account, signedIn, usage?.hasAvatar]);

  useEffect(() => {
    if (phone.trim()) return;
    const saved = (account?.email || "").replace(/\D/g, "");
    if (/^\d{11}$/.test(saved)) setPhone(saved);
  }, [account?.email]);

  useEffect(() => {
    if (wait <= 0) return;
    const timer = window.setInterval(() => setWait((left) => (left <= 1 ? 0 : left - 1)), 1000);
    return () => window.clearInterval(timer);
  }, [wait > 0]);

  useEffect(() => {
    if (!open) return;
    const frameId = window.requestAnimationFrame(() => {
      window.requestAnimationFrame(() => {
        setGrown(true);
        // With motion reduced there is no transition to end, so settle at once.
        if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) setSettled(true);
      });
    });
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") dismiss();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.cancelAnimationFrame(frameId);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const closingRef = useRef(false);

  function openSheet(next: "login" | "register" | "reset" | "change") {
    closingRef.current = false;
    const host = document.querySelector<HTMLElement>(".stage-settings .sheet.settings");
    if (!host) return;
    hostRef.current = host;
    setLegal(null);
    setAgreeHint(false);
    setSettled(false);
    setGrown(false);
    setMode(next);
    if (next === "change") setPhone(boundPhone);
    else if (!phone.trim()) setPhone(lastPhone());
    setPhoneGuard(true);
    setCaptchaOpen(false);
    setOpen(true);
  }

  function beginLogin() {
    openSheet("login");
  }

  useEffect(() => {
    if (!account || loginTicket <= seenLoginTicket) return;
    seenLoginTicket = loginTicket;
    if (!account.signedIn) openSheet("login");
  }, [account, loginTicket]);

  useEffect(() => {
    if (changeTicket === 0 || changeTicket === seenChange.current) return;
    seenChange.current = changeTicket;
    openSheet("change");
  }, [changeTicket]);

  function dismiss() {
    closingRef.current = true;
    setSettled(false);
    window.setTimeout(() => {
      setGrown(false);
      setLegal(null);
    }, LOGIN_OUT_MS);
    window.setTimeout(() => setOpen(false), LOGIN_OUT_MS + LOGIN_FADE_MS);
  }

  function onBloomEnd(event: TransitionEvent<HTMLDivElement>) {
    if (event.target !== event.currentTarget || event.propertyName !== "opacity" || !grown || closingRef.current) return;
    setSettled(true);
  }

  /** Nothing about the phone number leaves the computer until the user agrees. */
  function needsConsent() {
    if (mode === "change" || agreed) return false;
    setAgreeHint(true);
    return true;
  }

  async function loadCaptcha(forPhone: string) {
    setCaptchaText("");
    setBusy(true);
    try {
      const next = await cloudSmsCaptcha(forPhone);
      if (next.retryAfter > 0 && !next.captchaId) {
        setCaptchaOpen(false);
        setChallenge(null);
        setWait(next.retryAfter);
        notify(`请 ${next.retryAfter} 秒后再获取验证码`, "err");
        return;
      }
      setChallenge(next.captchaId ? next : null);
    } catch (error) {
      notify(cloudErrorMessage(error), "err");
      setCaptchaOpen(false);
    } finally {
      setBusy(false);
    }
  }

  function openCaptcha() {
    const target = mode === "change" ? boundPhone : phone;
    if (!target.trim()) {
      setPhoneHint("请填写手机号");
      return;
    }
    setPhoneHint("");
    if (needsConsent()) return;
    setCaptchaOpen(true);
    void loadCaptcha(target);
  }

  async function confirmCaptcha(event: FormEvent) {
    event.preventDefault();
    const target = mode === "change" ? boundPhone : phone;
    if (!captchaText.trim() || !challenge?.captchaId) {
      notify("请填写图中的验证码", "err");
      return;
    }
    setBusy(true);
    try {
      const retry = await cloudSmsSend(target, challenge.captchaId, captchaText.trim());
      setCaptchaOpen(false);
      setCaptchaText("");
      setChallenge(null);
      setWait(retry > 0 ? retry : 60);
      notify("验证码已发送", "ok");
    } catch (error) {
      const text = cloudErrorMessage(error);
      const seconds = waitSeconds(error);
      if (seconds > 0 || !text.includes("验证码不对")) {
        if (seconds > 0) setWait(seconds);
        setCaptchaOpen(false);
      } else {
        await loadCaptcha(target);
      }
      notify(text, "err");
    } finally {
      setBusy(false);
    }
  }

  function switchMode(next: "login" | "register" | "reset" | "change") {
    setMode(next);
    setCode("");
    setPassword("");
    setConfirm("");
    setPhoneHint("");
    setCodeHint("");
    setPasswordHint("");
    setCaptchaText("");
    setCaptchaOpen(false);
    setAgreeHint(false);
    setPhoneGuard(true);
    if (next === "change") setPhone(boundPhone);
    else if (!phone.trim()) setPhone(lastPhone());
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    const target = mode === "change" ? boundPhone : phone;
    const missingPhone = !target.trim();
    setPhoneHint(missingPhone ? "请填写手机号" : "");
    if (mode === "login") {
      const missingPassword = !password;
      setPasswordHint(missingPassword ? "请填写密码" : "");
      if (missingPhone || missingPassword || needsConsent()) return;
      setBusy(true);
      try {
        const next = await cloudPasswordLogin(phone, password);
        rememberPhone(phone);
        setPassword("");
        setOpen(false);
        setGrown(false);
        onSignedIn(next);
      } catch (error) {
        notify(cloudErrorMessage(error), "err");
      } finally {
        setBusy(false);
      }
      return;
    }
    const missingCode = !code.trim();
    const short = password.length < 8;
    const mismatch = password !== confirm;
    setCodeHint(missingCode ? "请填写验证码" : "");
    setPasswordHint(short ? "密码至少 8 位" : mismatch ? "两次密码不一致" : "");
    if (missingPhone || missingCode || short || mismatch || needsConsent()) return;
    setBusy(true);
    try {
      if (mode === "register") {
        await cloudPhoneRegister(target, code, password);
        rememberPhone(target);
        switchMode("login");
        setPhone(target);
        notify("注册成功，请登录", "ok");
      } else if (mode === "change") {
        await cloudChangePassword(code, password);
        setOpen(false);
        setGrown(false);
        notify("密码已修改，其他设备需要重新登录", "ok");
      } else {
        await cloudPasswordReset(target, code, password);
        rememberPhone(target);
        switchMode("login");
        setPhone(target);
        notify("密码已重设，请登录", "ok");
      }
    } catch (error) {
      notify(cloudErrorMessage(error), "err");
    } finally {
      setBusy(false);
    }
  }

  async function saveProfile(event: FormEvent) {
    event.preventDefault();
    const name = nickname.trim();
    if (!name) {
      notify("请填写昵称", "err");
      return;
    }
    setBusy(true);
    try {
      onUsage(await cloudUpdateProfile(name));
      setProfileOpen(false);
      notify("资料已保存", "ok");
    } catch (error) {
      notify(cloudErrorMessage(error), "err");
    } finally {
      setBusy(false);
    }
  }

  async function pickAvatar(file: File | undefined) {
    if (!file) return;
    setBusy(true);
    try {
      const image = await compressAvatarFile(file);
      const next = await cloudUpdateAvatar(image);
      onUsage(next);
      showAvatar(image);
      notify("头像已更新", "ok");
    } catch (error) {
      notify(cloudErrorMessage(error), "err");
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className={pro ? "account-card is-pro" : "account-card"}>
      <div className="account-card-top">
        {signedIn ? (
          <button type="button" className="account-avatar-btn" aria-label="修改资料" onClick={() => {
            setNickname(usage?.nickname?.trim() || "");
            setProfileOpen(true);
          }}>
            <span className="account-avatar">
              {avatar ? <img src={avatar} alt="" /> : <DefaultAvatar />}
            </span>
            <span className="account-avatar-edit" aria-hidden="true">
              <PencilIcon />
            </span>
          </button>
        ) : (
          <span className="account-avatar" aria-hidden="true">
            <DefaultAvatar />
          </span>
        )}
        <div className="account-who">
          <span className="account-email">{name}</span>
          {signedIn && (
            <span className="set-hint">
              {usage ? membershipText(usage) : down ? "暂时读不到订阅状态" : "正在读取账户…"}
            </span>
          )}
        </div>
        {signedIn ? (
          <button type="button" className={pro ? "account-plan chip accent" : "account-plan chip"} onClick={() => setPlansOpen(true)}>
            {pro ? "订阅版" : "基础版"}
          </button>
        ) : loading ? null : (
          <button type="button" className="account-login-toggle" onClick={beginLogin}>
            登录
          </button>
        )}
      </div>
      {down && (
        <button type="button" className="account-retry" onClick={onRetry}>
          重新连接
        </button>
      )}
      {open && hostRef.current &&
        createPortal(
          <div
            className={`login-bloom${grown ? " is-full" : ""}${settled ? " is-settled" : ""}`}
            onTransitionEnd={onBloomEnd}
          >
            <div className="login-stage">
              <button type="button" className="close-button login-return" aria-label="关闭登录" onClick={dismiss}>
                <CloseIcon size={14} />
              </button>
              <aside className="login-brand">
                <AppIcon className="login-mark" size={64} />
                <h2>Tip</h2>
                <p className="login-tagline">看一眼，就译好</p>
                <ul className="login-perks">
                  <li>免费翻译，装好即用</li>
                  <li>截图原位翻译，译文盖回原处</li>
                  <li>离线识别文字，截图不出本机</li>
                </ul>
              </aside>
              <div className="login-panel">
                {legal ? (
                  <LegalSheet which={legal} onBack={() => setLegal(null)} />
                ) : (
                  <form className="login-form" autoComplete="off" onSubmit={(event) => void submit(event)}>
                    <div className="login-decoy" aria-hidden="true">
                      <input type="text" tabIndex={-1} autoComplete="username" />
                      <input type="password" tabIndex={-1} autoComplete="current-password" />
                    </div>
                    <header className="login-head">
                      <h3>{mode === "login" ? "登录 Tip" : mode === "register" ? "注册 Tip" : mode === "change" ? "修改密码" : "重设密码"}</h3>
                      <p>
                        {mode === "login"
                          ? "使用手机号和密码登录"
                          : mode === "register"
                            ? "填写手机号、验证码和密码"
                            : "用短信验证码设置一个新密码"}
                      </p>
                    </header>
                    <label className="login-line" htmlFor="tip-account">
                      <PhoneIcon />
                      <input
                        id="tip-account"
                        name="tip-account-number"
                        inputMode="numeric"
                        autoComplete="off"
                        autoCorrect="off"
                        autoCapitalize="off"
                        placeholder="请输入手机号"
                        value={mode === "change" ? boundPhone : phone}
                        readOnly={mode === "change" || phoneGuard}
                        spellCheck={false}
                        data-1p-ignore="true"
                        data-lpignore="true"
                        data-form-type="other"
                        onPointerDown={(event) => {
                          if (mode === "change") return;
                          event.currentTarget.readOnly = false;
                          setPhoneGuard(false);
                        }}
                        onChange={(event) => {
                          setPhone(event.target.value);
                          setPhoneHint("");
                        }}
                      />
                    </label>
                    {phoneHint && <span className="field-warn">{phoneHint}</span>}
                    {mode !== "login" && (
                      <>
                        <label className="login-line" htmlFor="login-sms">
                          <ShieldIcon />
                          <input
                            id="login-sms"
                            inputMode="numeric"
                            autoComplete="one-time-code"
                            placeholder="请输入短信验证码"
                            value={code}
                            onChange={(event) => {
                              setCode(event.target.value);
                              setCodeHint("");
                            }}
                          />
                          <button type="button" className="login-code" onClick={openCaptcha} disabled={busy || wait > 0}>
                            {wait > 0 ? `${wait} 秒` : "获取验证码"}
                          </button>
                        </label>
                        {codeHint && <span className="field-warn">{codeHint}</span>}
                      </>
                    )}
                    <label className="login-line" htmlFor="login-password">
                      <LockIcon />
                      <input
                        id="login-password"
                        type="password"
                        autoComplete="off"
                        placeholder={mode === "login" ? "请输入密码" : "请设置密码"}
                        value={password}
                        onChange={(event) => {
                          setPassword(event.target.value);
                          setPasswordHint("");
                        }}
                      />
                    </label>
                    {mode !== "login" && (
                      <label className="login-line" htmlFor="login-confirm">
                        <LockIcon />
                        <input
                          id="login-confirm"
                          type="password"
                          autoComplete="off"
                          placeholder="请再次输入密码"
                          value={confirm}
                          onChange={(event) => {
                            setConfirm(event.target.value);
                            setPasswordHint("");
                          }}
                        />
                      </label>
                    )}
                    {passwordHint && <span className="field-warn">{passwordHint}</span>}
                    {mode !== "change" && (
                    <>
                    <div className={`login-consent${agreeHint ? " is-warn" : ""}`}>
                      <input
                        id="login-agree"
                        type="checkbox"
                        checked={agreed}
                        onChange={(event) => {
                          setAgreed(event.target.checked);
                          setAgreeHint(false);
                        }}
                      />
                      <label htmlFor="login-agree">我已阅读并同意</label>
                      <button type="button" onClick={() => setLegal("terms")}>
                        《Tip 用户协议》
                      </button>
                      <span>和</span>
                      <button type="button" onClick={() => setLegal("privacy")}>
                        《隐私政策》
                      </button>
                    </div>
                    {agreeHint && <span className="field-warn">请先阅读并勾选同意协议</span>}
                    </>
                    )}
                    <button type="submit" className="login-go" disabled={busy}>
                      {busy ? "请稍候…" : mode === "login" ? "登录" : mode === "register" ? "注册" : "保存新密码"}
                    </button>
                    {mode === "login" ? (
                      <div className="login-switch">
                        <button type="button" onClick={() => switchMode("register")}>
                          注册
                        </button>
                        <button type="button" onClick={() => switchMode("reset")}>
                          忘记密码
                        </button>
                      </div>
                    ) : mode === "change" ? null : (
                      <button type="button" className="login-switch-back" onClick={() => switchMode("login")}>
                        返回登录
                      </button>
                    )}
                  </form>
                )}
                <div className="login-social" hidden>
                  <p>使用社交账号直接登录</p>
                  <div className="login-social-row">
                    <button type="button" onClick={() => notify("微信登录还在准备", "info")}>
                      <span className="login-wechat" aria-hidden="true">
                        <WechatIcon />
                      </span>
                      微信
                    </button>
                    <button type="button" onClick={() => notify("QQ 登录还在准备", "info")}>
                      <span className="login-qq" aria-hidden="true">
                        <QqIcon />
                      </span>
                      QQ
                    </button>
                  </div>
                </div>
              </div>
            </div>
          </div>,
          hostRef.current,
        )}
      {captchaOpen && createPortal(
        <form className="account-pop" autoComplete="off" onSubmit={(event) => void confirmCaptcha(event)}>
          <div className="account-pop-card login-captcha-pop">
            <header>
              <h3>图形验证码</h3>
              <button type="button" className="close-button" aria-label="关闭" onClick={() => setCaptchaOpen(false)}>
                <CloseIcon size={14} />
              </button>
            </header>
            <p className="set-hint">输入图中字符，验证通过后才会发送短信</p>
            <button
              type="button"
              className="captcha-shot"
              aria-label="换一张验证码"
              disabled={busy}
              onClick={() => void loadCaptcha(mode === "change" ? boundPhone : phone)}
            >
              {challenge?.imageBase64 ? <img src={challenge.imageBase64} alt="" /> : "换一张"}
            </button>
            <input
              autoFocus
              autoComplete="off"
              autoCorrect="off"
              spellCheck={false}
              placeholder="请输入图中字符"
              value={captchaText}
              onChange={(event) => setCaptchaText(event.target.value)}
            />
            <div className="set-profile-actions">
              <button type="submit" className="primary" disabled={busy || !captchaText.trim()}>
                {busy ? "请稍候…" : "验证并发送"}
              </button>
            </div>
          </div>
        </form>,
        document.body,
      )}
      {profileOpen && createPortal(
        <form className="account-pop" onSubmit={(event) => void saveProfile(event)}>
          <div className="account-pop-card">
            <header>
              <h3>修改资料</h3>
              <button type="button" className="close-button" aria-label="关闭" onClick={() => setProfileOpen(false)}>
                <CloseIcon size={14} />
              </button>
            </header>
            <div className="account-pop-avatar">
              <label className="account-pop-avatar-hit" aria-label="更换头像">
                {avatar ? <img src={avatar} alt="" /> : <DefaultAvatar />}
                <input
                  type="file"
                  accept="image/*"
                  onChange={(event) => {
                    const file = event.target.files?.[0];
                    event.target.value = "";
                    void pickAvatar(file);
                  }}
                />
              </label>
              <span>更换头像</span>
            </div>
            <Field id="account-nickname" label="昵称">
              <input
                id="account-nickname"
                value={nickname}
                maxLength={32}
                onChange={(event) => setNickname(event.target.value)}
              />
            </Field>
            <div className="set-profile-actions">
              <button type="submit" className="primary" disabled={busy}>
                {busy ? "请稍候…" : "保存"}
              </button>
            </div>
          </div>
        </form>,
        document.body,
      )}
      {plansOpen && createPortal(
        <div className="account-pop">
          <div className="account-pop-card account-pop-plans">
            <header>
              <h3>订阅</h3>
              <button type="button" className="close-button" aria-label="关闭" onClick={() => setPlansOpen(false)}>
                <CloseIcon size={14} />
              </button>
            </header>
            <PlanCompare
              promoFree={promoFree}
              current={pro ? "pro" : "free"}
              onSubscribe={
                pro
                  ? undefined
                  : () => void openReleaseLink(TIP_SITE).catch((error) => notify(cloudErrorMessage(error), "err"))
              }
            />
          </div>
        </div>,
        document.body,
      )}
    </section>
  );
}

function compressAvatarFile(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const url = URL.createObjectURL(file);
    const image = new Image();
    image.onload = () => {
      const side = 256;
      const scale = Math.min(side / image.width, side / image.height, 1);
      const canvas = document.createElement("canvas");
      canvas.width = Math.max(1, Math.round(image.width * scale));
      canvas.height = Math.max(1, Math.round(image.height * scale));
      const context = canvas.getContext("2d");
      if (!context) {
        URL.revokeObjectURL(url);
        reject(new Error("这张图片处理不了"));
        return;
      }
      context.drawImage(image, 0, 0, canvas.width, canvas.height);
      URL.revokeObjectURL(url);
      const data = canvas.toDataURL("image/jpeg", 0.82);
      resolve(data.slice(data.indexOf(",") + 1));
    };
    image.onerror = () => {
      URL.revokeObjectURL(url);
      reject(new Error("请选择一张图片"));
    };
    image.src = url;
  });
}

function PencilIcon() {
  return (
    <svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true">
      <path d="M4 16.5V20h3.5L18.8 8.7l-3.5-3.5L4 16.5Z" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinejoin="round" />
      <path d="m13.8 6.7 3.5 3.5" stroke="currentColor" strokeWidth="1.6" />
    </svg>
  );
}

function LockIcon() {
  return (
    <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
      <rect x="6" y="10" width="12" height="9" rx="2" fill="none" stroke="currentColor" strokeWidth="1.5" />
      <path d="M8.5 10V8a3.5 3.5 0 0 1 7 0v2" fill="none" stroke="currentColor" strokeWidth="1.5" />
    </svg>
  );
}

function PhoneIcon() {
  return (
    <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
      <rect x="7" y="3" width="10" height="18" rx="2.2" fill="none" stroke="currentColor" strokeWidth="1.5" />
      <path d="M11 18.2h2" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
    </svg>
  );
}

function ShieldIcon() {
  return (
    <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
      <path d="M12 3.2 19 6v6.2c0 4-2.8 6.7-7 8.3-4.2-1.6-7-4.3-7-8.3V6l7-2.8Z" fill="none" stroke="currentColor" strokeWidth="1.5" />
      <path d="m8.8 12 2.1 2.1 4.3-4.4" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

function WechatIcon() {
  return (
    <svg viewBox="0 0 24 24" width="22" height="22" aria-hidden="true">
      <path fill="#fff" d="M9.2 4.2c-3.6 0-6.5 2.4-6.5 5.5 0 1.8 1 3.4 2.6 4.4l-.6 2.2 2.4-1.2c.6.2 1.3.3 2 .3.3 0 .6 0 .9-.1-.2-.5-.3-1.1-.3-1.6 0-3 2.8-5.4 6.3-5.4.2 0 .4 0 .6.1C15.6 6 12.6 4.2 9.2 4.2Z" />
      <path fill="#fff" d="M16.2 9.2c-3 0-5.4 2-5.4 4.5s2.4 4.5 5.4 4.5c.5 0 1-.1 1.5-.2l2 1-.5-1.8c1.3-.8 2.1-2.1 2.1-3.5 0-2.5-2.4-4.5-5.1-4.5Z" />
    </svg>
  );
}

function QqIcon() {
  return (
    <svg viewBox="0 0 24 24" width="22" height="22" aria-hidden="true">
      <ellipse cx="12" cy="13.2" rx="5.2" ry="6" fill="#fff" />
      <circle cx="10.2" cy="12.2" r="0.8" fill="#12b7f5" />
      <circle cx="13.8" cy="12.2" r="0.8" fill="#12b7f5" />
      <path d="M10.4 14.6c.5.5 1 .7 1.6.7s1.1-.2 1.6-.7" fill="none" stroke="#12b7f5" strokeWidth="0.8" strokeLinecap="round" />
      <path d="M7.4 11.2c-1.2.2-2 1-2 2.1M16.6 11.2c1.2.2 2 1 2 2.1" fill="none" stroke="#fff" strokeWidth="1.2" strokeLinecap="round" />
    </svg>
  );
}

function SyncGroup() {
  const notify = useNotice();
  const fileRef = useRef<HTMLInputElement>(null);
  const [status, setStatus] = useState<SyncStatus | null>(readSyncCache);
  const [busy, setBusy] = useState(false);

  function remember(next: SyncStatus) {
    keepSync(next);
    setStatus(next);
  }

  async function refresh() {
    remember(await syncStatus());
  }

  useEffect(() => {
    let alive = true;
    void syncStatus()
      .then((next) => {
        if (alive) remember(next);
      })
      .catch((error) => {
        if (alive) notify(cloudErrorMessage(error), "err");
      });
    return () => {
      alive = false;
    };
    // Refresh in the background. The cached list stays up while this runs.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  async function run(work: () => Promise<void>) {
    setBusy(true);
    try {
      await work();
    } catch (error) {
      notify(cloudErrorMessage(error), "err");
    } finally {
      setBusy(false);
    }
  }

  async function saveKey() {
    const saved = await syncExportKey();
    if (saved.startsWith("Tip 密钥文件")) {
      const blob = new Blob([saved], { type: "text/plain;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      link.href = url;
      link.download = "tip-recovery-key.txt";
      link.click();
      URL.revokeObjectURL(url);
      notify("密钥文件已开始下载，请把它存到只有你能打开的地方", "ok");
    } else {
      notify(`密钥文件已下载到 ${saved}`, "ok");
    }
    await refresh();
  }

  return (
    <Group
      title="隔空互联"
      foot="密钥文件用于加密便签、待办等所有经过服务器的数据，私钥仅存在本机，谨慎保管。订阅服务生效后，才会生成秘钥并开始同步。"
    >
      {status === null && <p className="set-hint sync-empty">正在读取设备…</p>}
      {status !== null && status.devices.length === 0 && <p className="set-hint sync-empty">还没有已登记的设备</p>}
      {status?.devices.map((device) => (
        <Row
          key={device.deviceId}
          label={device.name || "未命名设备"}
          hint={`${platformName(device.platform)} · ${device.thisDevice ? "这台电脑" : seen(device.lastSeenAt)}`}
        >
          {device.thisDevice ? (
            <span className="chip">这台电脑</span>
          ) : (
            <button
              type="button"
              className="danger"
              disabled={busy || !status?.ready}
              onClick={() =>
                void run(async () => {
                  remember(await syncRemoveDevice(device.deviceId));
                  notify(`已移除${device.name || "这台设备"}`, "ok");
                })
              }
            >
              移除
            </button>
          )}
        </Row>
      ))}
      <Row label="密钥文件">
        <div className="sync-actions">
          <button type="button" className="primary" disabled={busy || !status?.ready} onClick={() => void run(saveKey)}>
            下载
          </button>
          <button type="button" disabled={busy || !status?.needsKey} onClick={() => fileRef.current?.click()}>
            导入
          </button>
        </div>
      </Row>
      <input
        ref={fileRef}
        className="sync-file"
        type="file"
        accept=".txt,text/plain"
        onChange={(event) => {
          const file = event.target.files?.[0];
          event.target.value = "";
          if (!file) return;
          void run(async () => {
            setStatus(await syncImportKey(await file.text()));
            notify("密钥文件已导入，这台电脑可以读取云端内容了", "ok");
          });
        }}
      />
    </Group>
  );
}

function platformName(platform: string) {
  if (platform === "windows") return "Windows";
  if (platform === "macos") return "macOS";
  return platform || "未知平台";
}

function seen(value: string) {
  if (!value) return "还没有来过";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "最近在线";
  return `最近 ${date.toLocaleString("zh-CN", { hour12: false })}`;
}

function PlanCompare({
  current,
  onSubscribe,
  promoFree,
}: {
  current?: "free" | "pro";
  onSubscribe?: () => void;
  promoFree: boolean;
}) {
  return (
    <Group title="基础版与订阅版">
      <div className="plan-compare">
        <div className={`plan-col${current === "free" ? " is-current" : ""}`}>
          <div className="plan-col-head">
            <h3>基础版</h3>
            {current === "free" && <span className="chip accent">当前</span>}
          </div>
          <ul>
            <li>提供免费翻译，稳定与否取决于自身网络环境</li>
            <li>可以填写自己的翻译密钥</li>
            <li>截图、标注、文字识别、划词翻译</li>
            <li>登录后可使用录屏、屏幕画板、便签、待办</li>
          </ul>
        </div>
        <div className={`plan-col pro${current === "pro" ? " is-current" : ""}`}>
          <div className="plan-col-head">
            <h3>订阅版</h3>
            {current === "pro" && <span className="chip accent">当前</span>}
            <span className="plan-price">{promoFree ? "限时免费" : "¥5/月"}</span>
          </div>
          <ul>
            <li>基础版的全部功能</li>
            <li>云翻译，每月 10 万字</li>
            <li>
              隔空互联全部功能：
              <ul>
                <li>剪贴板多端共享，无障碍复制粘贴</li>
                <li>便签（含图片）、待办云端加密存储、跨设备共享</li>
              </ul>
            </li>
          </ul>
          {!promoFree && onSubscribe && (
            <button type="button" className="primary plan-go" onClick={onSubscribe}>
              前往订阅
            </button>
          )}
        </div>
      </div>
    </Group>
  );
}

function SecurityGroup({ onChangePassword, onSignedOut }: { onChangePassword: () => void; onSignedOut: (next: CloudAccount) => void }) {
  const notify = useNotice();
  const [open, setOpen] = useState<"password" | "delete" | null>(null);
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);

  function toggle(which: "password" | "delete") {
    setOpen(open === which ? null : which);
    setConfirm("");
  }

  async function run(work: () => Promise<void>) {
    setBusy(true);
    try {
      await work();
    } catch (error) {
      notify(cloudErrorMessage(error), "err");
    } finally {
      setBusy(false);
    }
  }

  const deleteAccount = () =>
    run(async () => {
      onSignedOut(await cloudDeleteAccount(confirm));
    });

  return (
    <Group title="账户安全">
      <Row label="修改密码">
        <button type="button" onClick={onChangePassword}>
          修改
        </button>
      </Row>
      <Row label="退出登录" hint="只退出这台电脑，账户和订阅都保留">
        <button type="button" onClick={() => void run(async () => onSignedOut(await cloudSignOut()))} disabled={busy}>
          退出
        </button>
      </Row>
      <Row label="注销账户" hint="永久删除账户、用量记录和剩余订阅，无法恢复">
        <button type="button" className="danger" onClick={() => toggle("delete")}>
          {open === "delete" ? "取消" : "注销"}
        </button>
      </Row>
      {open === "delete" && (
        <form
          className="set-profile-body account-form"
          onSubmit={(event) => {
            event.preventDefault();
            void deleteAccount();
          }}
        >
          <p className="set-hint profile-test error">注销后无法恢复，未用完的订阅时长也会作废</p>
          <Field id="account-delete-password" label="密码">
            <input
              id="account-delete-password"
              type="password"
              value={confirm}
              autoComplete="current-password"
              onChange={(event) => setConfirm(event.target.value)}
            />
          </Field>
          <div className="set-profile-actions">
            <button type="submit" className="danger" disabled={busy || !confirm}>
              {busy ? "请稍候…" : "永久注销"}
            </button>
          </div>
        </form>
      )}
    </Group>
  );
}

export function membershipText(usage: CloudUsage): string {
  const until = usage.planExpiresAt ? new Date(usage.planExpiresAt) : null;
  const day = until && !Number.isNaN(until.getTime()) ? until.toLocaleDateString("zh-CN") : "";
  if (usage.plan === "pro") {
    // Only the validity: the monthly quota lives in the plan sheet, not here.
    return day ? `订阅有效期至 ${day}` : "长期订阅";
  }
  return day ? `订阅已于 ${day} 到期，现在是基础版` : "基础版";
}
