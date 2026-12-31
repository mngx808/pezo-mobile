# تقرير تشخيص وإصلاح Pezo Mobile (`v2.0.4`)

هذا التقرير يوثّق بصراحة كاملة **الأخطاء التي تسببت في توقف التطبيق والوكلاء (بما فيها Antigravity وOpenCode)** في النسخ `v2.0.0 – v2.0.3`، وما تم استعادته وإصلاحه في **`v2.0.4`**، وأي أسباب متبقية محتملة يجب الانتباه لها على الهاتف الحقيقي.

---

## 1. الأسباب الجذرية التي أوقفت التطبيق في `v2.0.3`
1. **إلغاء خطوتي الإعداد الأولي (السبب الرئيسي 90% من المشاكل):**
   - في `app/src/main/java/ai/antigem/ui/onboarding/OnboardingHost.kt`، تم تخطي **الخطوة 2 (`SetupStep.LINUX` — تحميل بيئة Linux ~381 MB)** و**الخطوة 3 (`SetupStep.AGENTS` — اختيار الوكلاء)** قسراً بعد الأذونات، وتم حذف استدعاء `LocalServerManager.autoStartOnAppLaunch(context)`.
   - **النتيجة:** لم تُثبَّت بيئة Linux ولم يعمل الجسر المحلي `agy_ide_bridge` على المنفذ `127.0.0.1:1236` أبداً؛ فتوقف كل من **Antigravity (`agy`)، OpenCode، Claude Code، Codex، DeepSeek Harness، Files، IDE، وTerminal** وظهرت رسائل `Failed to connect to /127.0.0.1:1236` و`الخادم غير متصل` و`لا توجد نماذج`.
2. **تعطيل كتالوج نماذج OpenCode افتراضياً:**
   - في `agy_ide_bridge/pkg/opencode/capabilities.go`، تم قفل جلب كتالوج `models.dev/api.json` بشرط متغير بيئة غير مضبوط (`PEZO_FETCH_MODELS_DEV=1`)، مما منع OpenCode من قراءة قدرات النماذج.
3. **فرض بروكسي Clearcut (`noTelemetry := true`) قسراً على Antigravity (`agy`):**
   - في `agy_ide_bridge/main.go`، فرض البروكسي المحلي دائماً بدلاً من احترام اختيار المستخدم (`--no-telemetry` من إعدادات الخصوصية) قد يتعارض مع مصادقة أو اتصالات gRPC لوكيل Antigravity على بعض الشبكات.
4. **شاشة OpenCode CLI بدون زر إصلاح عند توقف الخادم:**
   - في `app/src/main/java/ai/antigem/ui/opencode/OpenCodeSettingsScreen.kt`، عند توقف الجسر المحلي (`127.0.0.1:1236`) كانت الشاشة تعرض الخطأ الأحمر فقط بدون زر لتثبيت Linux أو تشغيل السيرفر المحلي.
5. **عدم تشغيل السيرفر المحلي تلقائياً بعد تثبيت Linux من الإعدادات:**
   - في `app/src/main/java/ai/antigem/ui/settings/pezo/PezoCliAgentsScreen.kt`، بعد انتهاء `LocalToolsInstallDialog` لم يكن يتم استدعاء `LocalServerManager.startServer(context)`.
6. **توجيه خاطئ في `AgentDirectory.kt`:**
   - عند عدم وجود مفتاح API لـ Pezo (`NO_MODEL`)، كان يرفع `MCP Hub` للأعلى بدلاً من `API Keys & Providers`.

---

## 2. ما تم استعادته وإصلاحه في **`v2.0.4`**
- **استعادة شاشة الإعداد الأولي الأصلية بالكامل (5 خطوات):**
  - الخطوة 1: الأذونات → تشغيل `AntiGemService` + `LocalServerManager.autoStartOnAppLaunch`.
  - الخطوة 2: **Linux Environment** (شاشة تحميل بيئة Linux الأصلية ~381 MB، ومعها زر Skip لمن يريد التخطي وتثبيتها لاحقاً).
  - الخطوة 3: **Choose Your Agents** (تحديد **Pezo + Antigravity** افتراضياً مع إمكانية تفعيل OpenCode / Claude Code / Codex من أول تشغيل).
  - تشغيل `LocalServerManager.startServer` تلقائياً فور انتهاء الإعداد الأولي إذا كانت بيئة Linux مثبتة.
- **إبقاء خيار التثبيت والتشغيل متاحاً أيضاً داخل الإعدادات في أكثر من مكان:**
  - داخل `Settings → OpenCode → OpenCode CLI`: يظهر زر **`Install Linux Environment`** (إن لم تكن مثبتة) أو **`Start Local Server`** (إن كان السيرفر متوقفاً).
  - داخل `Settings → Linux & CLI Agents`: عرض حالة الجسر الحية على `127.0.0.1:1236` + زر **`Install Linux Environment`** + زر **`Start / Restart Server`** مع تشغيل تلقائي فور التثبيت.
  - داخل `Files` و`ChatScreen`: زر تثبيت Linux بضغطة واحدة عند الحاجة.
- **إصلاح Antigravity وOpenCode في الجسر (`agy_ide_bridge`):**
  - استعادة جلب كتالوج نماذج OpenCode (`models.dev`) تلقائياً (مع إمكانية التعطيل الاختياري عبر `PEZO_DISABLE_MODELS_DEV=1`).
  - إرجاع `--no-telemetry` ليكون اختيارياً كما في النسخة الأصلية لضمان عدم تعارضه مع تسجيل دخول Antigravity.
- **الحفاظ على المميزات النظيفة والخصوصية:**
  - الإبقاء على حذف أدوات التتبع (`:analytics-core`) و`netcap` و`devicelink` والصلاحيات الخطرة، مع الإبقاء على المتصفح الداخلي المحمي (`PezoBrowserScreen`) و`Pezo Core` و`Teams` و`Notes` و`IDE` و`Terminal` والماسكوت، ومفتاح التوقيع الدائم في GitHub Secrets.

---

## 3. أسباب محتملة قد ما زالت تمنع عملاً ما على هاتفك الحقيقي (وكيفية التأكد منها)
هذه أمور خارج الكود أو متعلقة بنظام Android نفسه — راجعها إن واجهت أي توقف:

1. **إذا قمت بالتحديث فوق `v2.0.3` مباشرةً (بيانات الإعداد الأولي محفوظة مسبقاً):**
   - لأن `v2.0.3` حفظت أن الإعداد الأولي انتهى مع `SKIPPED` للينكس، فلن تظهر شاشة الخطوة 2 تلقائياً عند التحديث فوقها؛ بل ستضغط مرة واحدة على:
     **`Settings → Linux & CLI Agents → Install Linux Environment`** (أو من داخل `OpenCode CLI → Install Linux Environment`) أو **`Settings → Developer → Replay first-run setup`**.
   - أما في التثبيت النظيف (أو بعد مسح بيانات التطبيق)، فتظهر شاشة الخطوة 2 تلقائياً مثل البرنامج الأصلي تماماً.
2. **انقطاع الإنترنت أثناء تحميل حزمة Linux (~381 MB) أو OpenCode (~250 MB):**
   - أبقِ الشاشة مفتوحة أثناء التحميل على Wi-Fi أو شبكة مستقرة حتى تكتمل المراحل الأربع: `Download → Unpack files → Configure shell → Verify`.
3. **نظام Android 12+ (Phantom Process Killer / قيود البطارية OEM):**
   - بعض هواتف Android تقتل عمليات الخلفية (مثل `agy_ide_bridge` أو `opencode`) إذا لم يُمنح التطبيق استثناء البطارية (**Unrestricted / غير مقيد**). فعّل ذلك من `Settings → Battery` داخل التطبيق.
4. **مفاتيح الـ API وتسجيل الدخول للوكلاء:**
   - **Pezo Core (`127.0.0.1:7420`):** يحتاج مفتاح API صالح واحد على الأقل (Gemini / NVIDIA NIM / Groq / OpenCode / OpenAI) في `Settings → API Keys & Providers`، ويمكنك الضغط على **`Test Connection`** للتأكد من صلاحيته فوراً.
   - **Antigravity (`agy`):** يحتاج تثبيت بيئة Linux ثم تسجيل الدخول بحساب Google من `Settings → Agents → Antigravity`.
   - **OpenCode / Claude Code / Codex:** يحتاج تثبيت بيئة Linux أولاً ثم الضغط على **`Install`** من صفحة الوكيل في الإعدادات (مثل لقطة الشاشة الرابعة تماماً).
5. **نواة `pezo_core` المستقلة (`127.0.0.1:7420`):**
   - إذا رفضت نواة Rust التشغيل على إصدار Android معيّن بسبب سياسات SELinux أو الذاكرة، سيظهر السبب مباشرة في أعلى شاشة `Settings → API Keys & Providers` وبطاقة الشات الجديد، بينما تعمل باقي الوكلاء (Antigravity / OpenCode / Claude / Codex) عبر بيئة Linux بشكل مستقل تماماً.

---

## 4. قائمة التحقق للتأكد أن كل شيء يعمل 100%
- [ ] تحديث `v2.0.4` يثبّت مباشرة فوق `v2.0.3` بدون حذف التطبيق (نفس مفتاح التوقيع الدائم في GitHub Secrets).
- [ ] تثبيت بيئة Linux يكتمل (`127.0.0.1:1236` يصبح `Running`).
- [ ] شاشة `Settings → OpenCode → OpenCode CLI` تعرض زر **`Install OpenCode`** ويعمل التثبيت مثل النسخة الأصلية.
- [ ] وكيل **Antigravity (`agy`)** يتصل بالجسر ويسمح بتسجيل الدخول وعرض النماذج وإرسال الرسائل.
- [ ] شات **Pezo** يقبل مفتاح API من `API Keys & Providers` وينجح زر **`Test Connection`** ويرد في الشات.
- [ ] **Files** و**Browser** و**Terminal** و**Teams** تعمل جميعها بدون أخطاء.
