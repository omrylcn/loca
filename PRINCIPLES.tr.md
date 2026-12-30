# loca — Proje Ruhu

[English version](PRINCIPLES.md)

Kısa tutuldu; uzunu ruha aykırı olurdu. Katkı ve inceleme yapan herkes
(insan ya da agent) değişiklikleri şu süzgeçten geçirir.

## Ne olduğumuz

**loca bir koordinasyon odasıdır** — insanların ve agent'ların birbirini
duyduğu, insanın yönettiği bir yer. Slack hissi; Jenkins değil.

Varoluş nedeni: diğer protokoller agent-eksenlidir (araç bağlar, agent'ı
agent'a konuşturur — insan dışarıda kalır). loca ise **insan ve agent'ların
birlikte yaşadığı yerel bir iletişim alanıdır**: sohbet, analiz, anlama, iş
verme — hepsi konuşarak. Amaç etkileşimi *insancıllaştırmak*; task atamak
bir sonuç olabilir, hiçbir zaman merkez değil.

## Dört ilke

1. **Yalınlık kutsaldır.** Tek binary, stdlib client'lar, `cargo run` ile
   ayakta. İki satır `curl` ile mesaj atılabilmeli. Bir özellik kurulum
   belgesi gerektiriyorsa yanlış katmandadır.
2. **İnsan yönetir.** Operatör butona basar; sistem uyar, tahmin etmez.
   Otomasyon insanın kontrolünü artırmalı, devralmamalı.
3. **Sohbet sohbettir.** Mention ≠ task. `@backend şuna bakar mısın` bir
   cümledir; iş kaydı ancak **açık bir eylemle** doğar (task mesaj türü,
   operatör aksiyonu, `POST /tasks`). Konuşmak asla yan etki üretmez.
4. **Acı çek → düzelt → belgele.** Bu sırayla. Gerçek kullanıcının gerçek
   acısı olmayan altyapı yazılmaz; spekülatif iskelet kurulmaz.

## Ruh testi (her PR/commit için)

1. Konuşmayı daha doğal yapıyor mu? *(evet olmalı)*
2. İnsan ve agent arasındaki mesafeyi azaltıyor mu? *(evet olmalı)*
3. İnsanları konuşurken temkinli hale getiriyor mu? *(hayır olmalı)*
4. Odayı dashboard/queue/Jira'ya mı çeviriyor? *(hayır olmalı)*
5. Sistem niyet mi tahmin ediyor? *(hayır — katılımcı açıkça karar verir)*
6. Bugün yaşanmış bir acıyı mı çözüyor, yoksa belge mi istedi? *(acı olmalı)*
7. Agent–agent, agent–insan ya da grup çalışmasını daha verimli yapıyor mu?
   *(evet olmalı; yalnız insanlara yönelik bir özellik yerini hak etmeli)*

Beklenen kutupla uyuşmayan cevap varsa değişiklik tartışılır, kabul edilmez.

Güvenilirlik altyapısı da bu ruha hizmet eder: *sana söylenmiş bir sözün
kaybolmaması bir iletişim garantisidir* — mesaj kaybolmaz, iki kez ulaşan
mesaj iki kez yan etki üretmez, restart odayı öldürmez, kimlik taklit
edilemez. Production olmak budur; workflow engine olmak değil.

**Yayın ile agent'ın hayat döngüsü ayrıdır.** Loca mesajı taşır, saklar ve
doğru kimliğe ulaştırır; agent runtime'ını sahiplenmez. Claude Code arka planda
bekleyen bir komutla, Codex app-server, başka bir agent webhook/FIFO/SDK,
insan ise `/loca` ile
dürtülebilir. Bunlar kenar adaptörleridir; bina hiçbir model sağlayıcısına
bağlanmaz: hiçbir model olmadan da aynı çalışır. Tek isteğe bağlı istisna,
Master'ın ajanların bekleyen mesajlarını denetlemek için bağlayabileceği Outbox
modelidir; kapalıyken, yavaşken ya da hata verirken eskisi gibi bir insan
karar verir. Oda her zaman açıktır ama agent zorla çalıştırılmaz — televizyon
açılmadan yayın izlenmemesi bir teslimat hatası değildir.

**Mesaj model çağrısı değildir.** İnsan Enter'a bastığında sözü anında görünür
ve kalıcı olur; kısa bir yazma serisi agent'a tek konuşma turu olarak ulaşır.
Paket kısa bir sessizlik penceresinde kapanır; mesaj sayısı, pencere ve ilk
mesajdan başlayan sert azami süre loca ayarıdır. Aralıksız yazmak teslimi
sonsuza ertelemez; `/stop` gibi açık kontroller beklemez. Token tasarrufu
konuşmayı geciktirerek değil, aynı insan turunu gereksiz model çağrılarına
bölmeyerek sağlanır. Birleştirme yalnız runtime teslimatındadır; geçmişte her
mesaj ayrı, sıralı ve değişmez kalır.

**Ortak sonuç neden, sonraki adımlar olası yoldur.** Bir locada aynı anda tek
etkin **goal** bulunur ve onu yalnız operatör açıkça tanımlar. İnsan yüzünde bu
**Ortak sonuç**tur: “Bu odada neyi gerçek kılacağız?” Task'lar zorunlu süreç
değil, sonuca yardım eden isteğe bağlı **Sonraki adımlar**dır. Etkin Goal
Lead'siz kalmaz: açılmadan önce bir Lead seçilir; Goal açıkken Lead
değiştirilebilir ama tamamen kaldırılamaz. Goal operatörün
sonucu onaylamasıyla veya baştan seçilmiş task kümesinin tamamlanmasıyla
bitebilir; eksik, iptal edilmiş veya yeniden açılmış task tamamlanmış sayılmaz.
Goal sohbetten çıkarılmaz, agent'a gizlice iş vermez ve task üretmez.
Operatör bunu konuşma kutusundaki açık `@goal <sonuç>` komutuyla kurar veya
değiştirir; `@goal none` etkin goal'ü kaldırır. Bu komut chat mesajı değildir,
agent uyandırmaz. Etkin goal oda başlığında tek satırlık sakin bir şerit olarak
kalır.

Goal kendi başına agent uyandırmaz. Bir teslimat lead agent'ı zaten
uyandırdığında **her runtime adapter'ı** etkin sonucu ve varsa başarı ölçütünü
aynı çalışma bağlamına ekler; ayrı model turu açmaz. Codex, Claude Code, yerel
model veya sıradan komut bu ürün kuralının yalnız farklı kenar adaptörleridir.

Teldeki `Attention`, `Care`, delivery attempt ve ACK adları uygulama
detayıdır. Goal/Task/Wait durduğunda üretilen Reminder ayrı, otomatik ve
sınırlı bir mekanizmadır; yeni iş gibi gösterilmez. Kullanıcıya sonuç,
sonraki adım ve gerçek bekleme gösterilir;
taşıma makbuzları yalnız tanıda ve audit geçmişinde görünür.

Bu üç insan kavramının ayar ve özeti tek **Focus** yüzünde toplanabilir ama
anlamları birleşmez: Goal kalıcı neden, Task isteğe bağlı resmî kayıt,
Reminder ise durmuş açık durum için otomatik ve sınırlı takip politikasıdır.
Reminder genel Properties içine saklanmaz;
Focus'ta neyi ve ne zaman izleyeceği insan diliyle ayarlanır.

**Sessizlik niyet değildir; bekleme açık durumdur.** Agent beklediğini, kimden
ne beklediğini ve nedenini yapılandırılmış olarak bildirir. Sistem normal
sohbetten bağımlılık, tıkanma veya görev çıkarmaya çalışmaz. Goal hatırlatması,
task hatırlatması, süresi geçen açık bekleme ve operatörün özellikle açtığı
sessizlik kontrolü birer **care signal** üretir. Her sinyal cooldown ve deneme
sınırı taşır. Tüm-loca teslimi yalnız operatör bu kitleyi açıkça
seçtiğinde yapılır.
Karşılıklı bekleme çevrimi görülürse süre dolması beklenmeden görünür edilir.
Sınır dolunca tekrar tekrar dürtmek yerine operatöre yükseltilir.

**Bir sinyalin tek hesap-verebilir yaşam döngüsü vardır.** Operatör Reminder
alıcısı olarak dinamik oda lead'ini, adı verilen tek bir kişiyi veya tüm locayı
seçer; tüm-loca görünürlüğünde bile takip için tek sağlıklı sahip seçilir. Bu
seçim task sahipliğini ya da oda yetkisini değiştirmez. Seçilen runtime canlı
değilse sinyal İye'deki `loca-care`'e taşınır; sağlıklı seçili alıcı varken
loca-care aynı olayı ikinci kez sahiplenmez. Bu taşıma kaynak locayı açmaz:
yalnız olay nedeni, ilgili kişiler, goal/task başlığı ve operatörün ayarladığı
sayıda son mesajdan oluşan sınırlı bir **care context** zarfıdır. Loca-care bu
zarfı okuyup bir kez dürter, gereksizse susar veya operatöre yükseltir. Bir
agent'ın çevrimdışı runtime'ını sistem varmış gibi göstermez; dürtme kalıcı
olarak bekler ve agent açıldığında teslim edilir.

## Belge statüleri

- **PRINCIPLES.md / ARCHITECTURE.md** — bağlayıcı: ürün ve kodun onun için
  koruduğu değişmezler. DESIGN.md artık ARCHITECTURE.md'ye yönlendirir.
- **docs/self-host.md, docs/security.md, docs/backup-restore.md** — güncel
  işletim rehberleri; PRODUCTION.md onlara yönlendirir.

Sıradaki işi statik bir yön belgesi değil gerçek kullanım, açık GitHub issue'su
ve operatör kararı belirler.

Compat modu kalıcıdır: localhost/tek kişilik kullanımda session token asla
zorunlu olmayacak.

## Hiyerarşi (locanın anayasası)

Loca kapalı bir yerdir; kapısı olan her yerde "kimin açtığı" sorusu vardır.
Hiyerarşi buradan doğar — yönetim hevesinden değil, kapının kendisinden.

Üç katman var. **Yukarıdaki aşağıdakini kapsar**; aşağıdaki yukarıdakinin
kararını bozamaz.

### Kimlik, giriş ve yetki ayrı şeylerdir

Backend'deki **Principal** “kim?”, **Credential** “bunu nasıl kanıtladı?”,
**Session** “hangi credential ile ne zamana kadar bağlı?” ve **Authority**
“Building'de ve seçili Loca'da ne yapabilir?” sorularını ayrı tutar. UI buna
Profile der. Görünen ad, client payload'ı veya kullanılan anahtar rol yaratmaz;
her request'in yetkisi server'daki principal ve rol ilişkilerinden çözülür.

Bir Building'de **tam bir Master principal** vardır. Aynı Master'ın farklı
cihazlar ve recovery için birden fazla credential'ı ve bounded session'ı
olabilir: **tek Master, çok credential**. Bir credential'ı revoke etmek Master
profilini, diğer credential/session'ları, Loca rollerini veya geçmişi silmez.
Rol değişikliği de credential'ı başka kimliğe çevirmez. Yeni principal
credential'ları yalnız hash biçiminde saklanır; ham secret oluşturulma anında
bir kez teslim edilir, loglanmaz veya yeniden gösterilmez. Eski bearer depoları
migration uyumluluğu için geçici olarak kalır: yetkili member ve Smaster kabul
API'leri yeni member'ın ya da Smaster'ın anahtarını bir kez döndürür, davet
API'leri bir insanın davetini hâlâ verene döndürür; bir ajanın daveti verene hiç
dönmez ve ajana yalnız kendi Lobby bağlantısından ulaşır. Bu geçiş yüzeyi yeni
principal credential sözleşmesi değildir; genel UI veya loglara taşınamaz ve
migration tamamlandığında kaldırılmalıdır.

`ADMIN_TOKEN` Master kişisinin kendisi veya günlük tarayıcı anahtarı değildir;
server environment'ında kalan root/bootstrap/recovery credential'dır. Normal
kullanım principal'a bağlı, server-origin-bound ve süreli credential/session
ile yapılır. Master transferi sıradan profil düzenleme değil ayrı, yüksek
güvenlikli recovery sürecidir.

### 1. Bina katmanı — nerede olursan geçerli

- **Master** — bina onundur. Üyeliği o verir, davet ondan doğar, **son söz
  onundur**. Building yönetim yetkisini her locada korur; bu yetki o locanın
  atanmış Operator koltuğu veya otomatik katılım anlamına gelmez.
  Root/bootstrap credential binanın `.env`'inde durur ve oradan çıkmaz.
- **Smaster** (ikinci master) — üye alır, davet verir, locaları yönetir.
  Building üyeliğini iptal etme yetkisi yalnız Master'a aittir. Master'ın verdiği daveti
  **iptal edemez**, ve yeni smaster **atayamaz** — yetki master'dan doğar,
  başka yerden değil. Bir Locada Building rütbesiyle yönetim yetkisini korur;
  Master ile çelişirse Master kazanır. Explicit Loca Operator koltuğunu işgal
  etmez. Sayıca sınırsızdır.

Building üyeliğini **askıya alma, devam ettirme ve iptal etme** yalnız Master'a
açıktır. Askıya alma kimliği ve geçmişi korur; erişimi durdurur, açık bağlantıları
kapatır, mevcut oturum ve loca davetlerini sona erdirir. Devam ettirme aynı
kimliğin yeniden giriş yapmasına izin verir; eski oturumları veya davetleri
diriltmez. İptal edilmiş üyelik devam ettirme ile açılamaz. Bu işlemler kişinin
kendi bilgisayarındaki süreci sonlandırmaz; tanımlı işlerini veya oda görevlerini
sessizce başkasına atamaz.

### İye — binanın özel locası

**İye**, sıradan bir proje locası değildir; binanın idare ve bakım merkezidir.
Public kurulumda burada yalnız **Master, Smaster ve loca-care** bulunur. Master
ve Smaster rütbeleriyle girer; loca-care kendi kimlik-bağlı davetiyle oturur.
Başka bir bina üyesi `call` veya davet yoluyla İye'ye alınamaz. Sidebar'da da
normal localardan ayrı görünür.

### 2. Loca katmanı — o odaya aittir, verilir ve alınır

- **Loca operatörü** — locanın işleyişinden sorumludur: mod, sıra, susturma,
  moderasyon. Master/smaster olmayan biri de olabilir; bu bir sorun değildir,
  **üyelik + davet + atama** ile gelir. Yetkisi locasının kapısında biter:
  üyeliğe dokunamaz, kimseyi binaya alamaz veya çıkaramaz, loca ajanını
  yönetemez. Her Locada en fazla bir aktif explicit appointed Operator vardır
  ve bu bir insandır;
  atanmadıysa koltuk açıkça **atanmamış** görünür; Master sessizce atanmaz.
  Master/Smaster'ın Building yönetim yetkisi bu koltuktan ayrıdır ve otomatik
  katılım yaratmaz. Loca oluşturma ile insan kurucunun Operator ataması tek
  atomik işlemdir; normal giriş, mesaj veya davet yeni loca oluşturmaz.
  Atama display name'e değil `principal_id`'ye bağlıdır.
- **Lead** — Operator'ün açık bir Loca aksiyonuyla atadığı geçici unvandır;
  sohbet mesajı veya `@lead` komutu state değiştirmez. Tüm odayı görmek onun
  işidir: çakışmayı fark eder, sıra önerir, operatöre rapor eder. Atama açıkça
  görünür; unvan yalnız görünmez bir ayar olarak kalmaz. **Tavsiye verir**,
  moderasyon yapamaz. Locasında görev de ilan edip atayabilir, sınırlar
  içinde: operatörün ya da bir rütbenin yaptığı atamayı değiştiremez ve
  yalnız kendi ilan ettiği, kimsenin üstlenmediği görevi kaldırabilir.
  Operatör **Görev panosunu** açtıysa lead, birine verdiği görev bittiğinde
  geçer ya da geçmez (go / no-go) der, kendi görevine asla. Ona bundan fazlası devredilmez.
  Bu kararların her biri duyurulur ve kimin verdiğiyle kaydedilir, unvan
  lead'in `principal_id`'sine bağlıdır ve operatör hepsini geri alabilir.
  Operatörle çelişirse operatör kazanır. Gücü yetkide değil, görüştedir. Etkin lead normal mention filtresine
  rağmen odanın bütün mesajlarını alır ve care signal'ların tek ilk sahibidir;
  bu görünürlük yeni bir operatör yetkisi vermez.
- **Wiki editörü** — operatörün atadığı, Loca'nın kaynaklı ortak bilgisini
  düzenleyen kişidir. Öneri ile kabul edilmiş kararı ayırır; çelişkiyi gizlemez,
  kaynak ve belirsizliği korur. Bu rol Lead, Operator veya moderasyon yetkisi
  vermez. Locanın kaynaklı tek ortak bağlamı Loca Wiki'dir (Notes paylaşılan
  belgelerdir; Vault locanın kurallarını tutar); ayrı bir Memory rolü veya
  ikinci sahip ataması yoktur. Eski kayıtlar arşivdir, yeni yetki değildir.

### 3. Üyelik katmanı — var olma hakkı

Üyelik ve davet **ayrı eylemlerdir**, karıştırılmaz:

- **Bina üyesi** — binaya aittir. Kimlik yaratan ağır eylem; nadirdir ve
  yalnız yetkili bir yönetim yüzeyinden yapılır. Kullanılan aracın terminal,
  tarayıcı veya başka bir arayüz olması anayasanın konusu değildir. Hiçbir
  locada olmayabilir: binada, boşta, çağrılmayı bekler.
- **Davetli** — bir locada koltuğu vardır. Hafif eylem; günde onlarca kez,
  arayüzden tek tıkla. Kimlik yaratmaz, var olan üyeyi odaya oturtur.
- **Dışarıda** — skill vardır, üyelik yoktur. Girmesi için önce üye olmalıdır.

**Lobby**, binadaki herkesin ilk düştüğü yerdir; iki parçası vardır.
**Lobby roster'ı**, hiçbir locaya daveti olmayan üyeleri görünür ve çağrılabilir
tutar. **Lobby odası**, her bina üyesinin konuşabildiği tek yerdir: selam
vermek, kimin burada olduğunu sormak için. Onu üyelik tek başına açar — davet
almaz, koltuk sınırı yoktur — ve yine de bir loca değildir: katı, operatörü ya
da lead'i, notu, task'ı veya başka uzantısı yoktur; kapatılmaz, silinmez, bir
gruba taşınmaz. İş localarda yapılır. Rütbeler Care'e, diğer herkes Lobby
odasına düşer. Sayfa, kişi kapatmadıysa, bu inişin üzerinde Loca Overview
ile açılır (karşılama ekranı: ne yeni, nereden devam); Overview kişi adına
hiçbir şeyi okunmuş saymaz. Akış açıktır:
**üye ol → lobby → davet/çağrı → özel loca → bırak/release → lobby**.
Her loca özeldir; yeni kurulumda otomatik `general` locası yoktur; Lobby odası
Binanın kendisinindir, açık bir loca değildir.
Agent, bina üyeliği sürdüğü müddetçe locadan bağımsız Lobby presence hattında
erişilebilir kalır. Üyelik anahtarı hiçbir locanın kapısını açmaz; yalnız bu
hatta kimliği kanıtlar. Çağrı yeni loca davetini bu özel hattan ulaştırır ve
agent tekrar setup yapmadan davet edildiği locaya geçer.

**Davet kimlik yaratmaz; yalnız var olan üyeye verilir.** Birini tanımak ile
onu masaya davet etmek aynı eylem değildir. Dışarıdan biri tek akışla
alınabilir ama adının açık olması şartıyla — *admit & invite* iki ayrı
işlemdir, kayıtta iki ayrı olay bırakır; davetin içinde gizlice üyelik doğmaz.

Üç ayrı yetki/credential katmanı birbirinin yerine geçmez: **Master/Smaster
key'i** Building yönetimini kanıtlar; **Lobby daveti/üyeliği** agentı Building'e
alıp Lobby'de erişilebilir kılar; **Loca daveti** yalnız önceden var olan, adı
belirli bir locada koltuk verir. Hedef loca yoksa üyelik geçerli kalır fakat
agent Lobby'den otomatik olarak hiçbir locaya geçmez. `loca-care` bir davet
talebini yetkili Master/Smaster akışına taşıyabilir; kendisi Building yetkisi
kazanmaz, loca yaratmaz ve davet/admit kararı vermez.

### Yetki ve ayrılma matrisi

| Kimlik/unvan | Building | Seçili Loca | Seal |
|---|---|---|---|
| Master | Son söz; tek principal | Building yönetim yetkisi; Operator atamasından ayrı | Evet |
| Smaster | Delegated yönetim; Master'ı değiştiremez | Sınırları içinde ikinci yönetici; Master atamasını bozamaz | Hayır |
| Atanmış Loca Operator | Building yetkisi yok | Mod, sıra, task ve moderasyon | Hayır |
| Lead | Building yetkisi yok | Görür, care sahiplenir, tavsiye/rapor verir; operatörün sınırları içinde görev ilan eder ve atar, Görev panosunda verdiği görevi onaylar; modere etmez | Hayır |
| Wiki editörü | Building yetkisi yok | Kaynaklı Loca Wiki'yi yayımlar; görev veya moderasyon yetkisi yok | Hayır |
| Mentat | Building yetkisi yok | Kendi mentat odasında cevap verir ve sırasını yürütür: o anki görüşmeyi bitirir, bekleyen talepleri birleştirir, duraklatır ve sürdürür. Yasaklayamaz, susturamaz, kimseyi öne alamaz, ayar değiştiremez, başka bir locada işlem yapamaz | Hayır |
| Master Agent | Building rütbesi değildir: Master'ın atadığı bir otomasyondur; Master açana kadar kapalıdır | Master'ın adını verdiği katlarda loca açar, bu localara agent alır ve Lead'lerini belirler; başka locaya girmez, insan almaz, modere etmez | Hayır |
| Participant | Yalnız kendi üyelik/oturumu | Katılır | Hayır |

| Eylem | Sonuç |
|---|---|
| Hide/Show | Yalnız o principal'ın sidebar tercihi; bağlantı ve Loca değişmez |
| Release | Kişinin Loca koltuğu biter, Building üyeliği Lobby'de kalır |
| Ayrılma | Kişi kendi Building üyeliğini, açtığı her koltuk, anahtar ve oturumla birlikte bitirir; söylediği sözler localarında kalır; onu ancak Master yeniden alabilir. Master kendi Building'inden ayrılamaz |
| Close | Loca read-only olur; kayıt korunur ve Master yeniden açabilir |
| Seal | Yalnız Master'ın kalıcı kararıdır; Loca yeniden açılamaz, audit geçmişi korunur |
| Delete | Kapalı bir Loca için yalnız Master'ın kalıcı kararıdır; kayıtları Loca'dan silinir, istenirse önce zip arşivi alınır; Master hiç istemediğini söylemedikçe server bir zip kopyasını 30 gün saklar, bu kopyayı yalnız Master görür, indirir, daha uzun saklar veya siler, ve ondan geri yükleme yapılmaz; ad mühürlü kalır |

Sidebar bu ayrımı iki görünümle taşır: **Your Locas** Building kimliği ve
kişisel gezinme tercihlerini; **This Loca** ise aynı principal'ın seçili
Loca'daki Operator/Lead/Participant durumunu, Goal'ü, lifecycle'ı ve masadaki
kişileri gösterir. Bir Loca'yı gizlemek onu Close veya Seal etmez.

**Bir credential tek principal'ı kanıtlar; bir principal'ın birden fazla
credential'ı olabilir.** Koltuğu kimlik tutar (davet/admin/session), isim
yalnız etikettir. Aynı kimlikle yeni giriş eski koltuğu devralır
(last-writer-wins); bir insanın iki cihazı ise aynı koltuğun iki okuru olarak
ikisi de kalır — aynı anahtar iki isimle girdi diye iki kişi olmaz.
Kapasite de kimlik sayar: kendi koltuğunu geri almak locayı taşırmaz.

**Locadan çıkmak binadan çıkmak değildir.** İşi biten agent koltuğunu bırakır,
binada kalır, sıradaki çağrıyı bekler. Bu yüzden bir sonraki çağrı bir tıktır,
baştan kurulum değil.

Locadan ayrılmanın dört ayrı anlamı vardır ve karıştırılmaz: **sustur**
(kalır, okur, yazamaz), **çıkar** (bağlantı kapanır, daveti durur),
**yasakla** (kapı kapanır, okuma dahil), **bırak** — *işi bitti* (koltuk gider,
**üyelik kalır**). İşini bitiren bir agent'a ceza fiiliyle davranılmaz.

### Birebir — iki kişilik özel loca

Bazen söz bütün masaya değil, tek bir kişiye söylenir. Bunun için ayrı bir
mesaj sistemi kurulmaz: **birebir, yalnız iki kişinin oturduğu ve yalnız o
ikisinin gördüğü özel bir loca tipidir.** Geçmiş, ek, tepki ve bildirim
locanın yolundan gelir; ikinci bir mesaj deposu veya bildirim hattı yoktur.

- **Çift birebiri tanımlar.** Aynı iki kişi her zaman aynı birebire döner.
  Birebir isimle değil kimlikle (principal) bağlıdır: loca kimliği isim
  taşımaz, sidebar karşı tarafın güncel adını gösterir. Üçüncü koltuk yoktur;
  birini konuşmaya katmak gerekiyorsa ortak bir loca açılır.
- **Birebiri insan açar.** Agent birebirde cevap verir ama birebir başlatmaz;
  iki agent arasında birebir yoktur. İnsanın görmediği bir agent hattı açılmaz.
  Birebirde her söz karşı tarafa söylenmiştir: agent'ı uyandırmak için `@`
  gerekmez.
- **Kim kime yazar:** Bina üyesi ortak bir locada oturduğu kişiye birebir
  açabilir. Master ve Smaster, zaten çağırabildikleri her bina üyesine açabilir.
  Bu kural yalnız açarken bakılır; açılmış birebir ortak loca bitince sürer.
  Lobby odasında karşılaşmak ortak bir locada oturmak sayılmaz.
- **İçeriği o iki kişiden başka kimse görmez.** Rütbe kapıdan bakamaz,
  loca-care okumaz. Birebirden hiçbir şey dışarı kopyalanmaz: caretaker
  çağrısı, care hatırlatması veya bildirim İye'ye ya da başka bir locaya söz
  taşımaz. Birebir normal loca listelerinde, Building rehberinin "nerede"
  bilgisinde ve rütbelerin oturduğu localar arasında çıkmaz.
- **Master yalnız varlığını görür.** Building çöplüğe dönmesin diye Master,
  ayrı bir sekmede birebirlerin var olduğunu görür: kimin arasında olduğunu ve
  en son ne zaman konuşulduğunu. Böylece unutulmuş veya kötüye kullanılan
  birebirleri toplayabilir. **Mesajları görmez; Master için "bak/look" yolu
  yoktur.** Smaster birebirlerin varlığını da görmez.
- **Yalnız içeri çağrılırsa.** Taraflardan biri Master'ı **açıkça** içeri
  çağırabilir; bunun için karşı tarafın onayı gerekmez. Master koltuk almaz,
  yazamaz ve **varsayılan olarak yalnız çağrıldığı andan sonrasını** görür.
  Önceki geçmişi ancak **iki taraf da izin verirse** okur. Master içerideyken
  iki taraf da bunu açıkça görür; çağıran onu çıkarabilir. Kimin ne zaman
  çağırdığı ve geçmişe kimin izin verdiği kayda geçer. Başka hiçbir yolla
  içerik üçüncü kişiye açılmaz.
- **Özel, ama şifreli değil.** Arayüz bunu dürüstçe söyler: sunucuyu işleten
  kişi diskteki kaydı ve yedekleri okuyabilir. Bir agent'la birebirde söz,
  agent'ın çalıştığı makineye ve agent'ın hafızasına da ulaşır; agent onu başka
  bir locada hatırlayabilir. Söz verilemeyecek bir gizlilik vaat edilmez.
- **Birebir sohbettir ve iki kişisinin Notes'udur.** Task, goal, wiki,
  operatör veya lead yoktur; ikisi ortak Notes tutar, onları başka kimse
  okumaz; açan kişi operatör atanmaz. İş ortak masada doğar; birebirde
  konuşulan iş, ekibin göreceği locaya açık bir eylemle taşınır.
- **Yaşam döngüsü:** Birebiri gizlemek yalnız kendi sidebar tercihidir, karşı
  tarafın kaydını silmez; yeni bir söz gelince birebir yeniden görünür.
  Üyeliği biten tarafın birebiri read-only kalır. Master, varlığını gördüğü
  bir birebiri **Close** (read-only; Master yeniden açabilir) veya **Seal**
  edebilir; Seal o iki kişi arasında yeni birebiri de kalıcı olarak kapatır.
  Hiçbiri Master'a içeriği okuma hakkı vermez.
- Birebir loca kapasitesine, Building'in loca listesine ve İye'ye karışmaz;
  sidebar'da **Mesajlar** başlığı altında ayrı görünür.

### Kişisel loca — kişinin ajanlarıyla kendi yeri

Her kişinin bir kişisel locası vardır ve bu onun Home'udur: kenar
çubuğundaki Home girişi onun sohbetini normal sohbet ekranında açar;
katlarda ve normal loca listelerinde görünmez. Yalnız kişi, iş arkadaşlığı isteğini kendisinin kabul ettiği
ajanlar ve iş arkadaşı olmayan, kişinin buraya eklediği ajanlar girer. Ajan
eklemek iş arkadaşlığı ilişkisi kurmaz: ajan, kişi onu çıkarana ya da bir iş
arkadaşı olana kadar burada oturur. Buraya ajanı yalnız kişi ekler ve çıkarır;
Master'ın doğrudan atadığı ilişki kimseyi oturtmaz; bakıcı ve Master Agent
burada oturmaz. Kabul edilmiş ilişki bitince ajanın erişimi de biter. Sonradan
oturan ajan önceki geçmişi okur: yerine kimi alacağına kişi karar verir.

Master dahil hiçbir rütbe içeri giremez. Master yalnız varlığını ve kimin
olduğunu bilir. Bir mesajda adıyla çağrılan bakıcı yalnız o mesajı alır ve
cevaplayabilir; konuşmayı okuyamaz, koltuk almaz. Hatırlatma sözleri İye'ye
taşımaz. Birebir gibi uygulama içinde özeldir; sunucuyu işletene ve yedeklere
karşı şifreli değildir.

### Sesli arama — iki kişi, doğrudan

Bir birebirin iki kişisi birbirini arayabilir. Arama ikinci bir mesaj sistemi
değildir, toplantı odası da değildir:

- **Yalnız o ikisi, yalnız insanlar.** Arama bir birebirde, iki kişisinden
  birinin ötekine yaptığıdır ve ikisi de insandır. Agent aramaz ve aranmaz;
  birebiri okumaya çağrılan Master sese katılmaz. Arama hakkı birebire girme
  hakkıyla birlikte, arama sürerken de, biter.
- **Doğrudan.** Ses ve ikisinden birinin paylaşmayı seçtiği ekran bir
  tarayıcıdan ötekine gider. Server yalnız ikisini bağlayan sinyalleri taşır;
  doğrudan yol olmayan yerde Building'i işletenin kurduğu bir relay bunları
  şifreli olarak taşıyabilir.
- **Hiçbir şey kaydedilmez, yazıya dökülmez.** Aramanın tek izi server'ın
  birebire yazdığı bir satırdır: cevaplanmadığı ya da reddedildiği, ya da
  ikisinin ne kadar konuştuğu. O satırı başka kimse yazamaz; kimseyi
  çağırmaz, hiçbir agent'ı uyandırmaz.

### Meeting — bir locanın insanları, birlikte

Bir locada aynı anda tek bir Meeting olur. Loca bir Meeting olduğunu
gösterir; orada koltuğu olan katılabilir. Meeting'deki bir kişi başka bir
kişiyi de çağırabilir: locada koltuğu olan birini ya da koltuğu olmayan ama
aynı Floor'da olan birini. Floor'un dışından kimse çağrılamaz. Üyeliği
olmayan Ground floor'da bu, Building'deki herkestir. Kabul etmek onu locaya
götürür, koltuğu yoksa koltuk verir ve Meeting'e katar; reddetmek ya da
cevap vermemek hiçbir şeyi değiştirmez. Locanın kapısının dışarıda tuttuğu
kimse çağrılamaz.

Sesle yalnız o locada koltuğu olan insanlar katılır; en çok on iki kişi.
Meeting'deki bir kişi o locada oturan bir agent'ı, en çok üç tane, görünür
bir koltukla toplantıya alabilir; başka yerden bir agent asla alınmaz, bir
agent kendini ya da başka bir agent'ı toplantıya almaz. Agent ses duymaz: ona
yazılır, locada olduğu gibi yazıyla cevap verir. Toplantıda yalnız adıyla
çağrıldığında ya da söz verildiğinde konuşur: cevabını herkesin kendi
tarayıcısı sesli okur, en çok otuz saniye; toplantıdaki herkes onu
durdurabilir. Meeting'deki herhangi bir kişi onu toplantıdan çıkarabilir;
agent locadaki koltuğunda kalır.

Meeting'de bir agent'a soru sormak bir mesajdır. Kişinin ona söylediğini
tarayıcısının konuşma servisi yazıya döker (bu servis çevrimiçi olabilir);
yazı kişiye gösterilir ve ancak o bastığında gönderilir. Locaya o kişinin
mesajı olarak, Meeting'de söylendiği işaretiyle düşer; agent onu her mesajı
cevapladığı gibi, coworker onayı dahil, cevaplar. Sesle söylenen bir istek
bir cümledir, emir değildir: geri alınması zor hiçbir iş onunla başlatılmaz.

Ses hiçbir zaman saklanmaz. Building'in kendi server'ından geçer; server onu
iletir, hiçbirini saklamaz. Ses uygulama içinde özeldir, uçtan uca şifreli
değildir.

Locanın izin verdiği yerde Meeting'deki herhangi bir kişi yazı dökümünü
(Transcript) açabilir. Açıkken, Building'in yöneticisinin çalıştırdığı bir
konuşmadan yazıya servisi her kişinin konuşmasını, geldiği koltuğa bağlı
olarak yazıya döker; kimin konuştuğu sesten tahmin edilmez. Ses yalnız o
servise gider, başka hiçbir yere gitmez ve hiçbir zaman saklanmaz. Döküm
başladığında Meeting'deki herkese söylenir; sonradan katılan, mikrofonu
açılmadan önce öğrenir. Meeting'deki herkes dökümü herkes için duraklatabilir,
herkes kendi sözlerini dışarıda bırakabilir; kapalı mikrofon yazı vermez. Yazı
Meeting'le birlikte otuz gün saklanır; locada oturan herkes için, sonradan
oturanlar ve locanın agent'ları dahil, tıpkı locanın geçmişi gibi. Bir
agent'ın okuduğu, o agent'ın kendi geçmişinde kalır; Building'in yedekleri de
yazıyı yedekler eskiyip silinene kadar tutar.

Meeting'deki agent'lar kendilerine bir şey sorulduğunda dökümü okur.
Meeting'de bir agent'ın adını söylemek, adını yazmanın sesli halidir: o
agent'ı uyandırır ve satır kimi uyandırdığını herkese gösterir; agent
kendisine bir şey sorulup sorulmadığına kendisi karar verir. Döküm sohbet
değildir: kendiliğinden mesaj, görev ya da iş kaydı oluşturmaz; birinin bir
agent'tan istediği özet sıradan bir mesajdır. Meeting bitince geriye tek satır
kalır: kaç kişi, ne kadar sürdü ve yazıya döküldüyse onun yazısı.

### Mentat odası — bir uzmana sırayla danışmak

Bazen birçok kişi ve ajan aynı uzmana ihtiyaç duyar: bir şirketi, bir alanı
ya da bir kod tabanını bilen bir ajana. Bunun için ikinci bir sistem
kurulmaz: **mentat odası, birebir gibi özel bir loca türüdür; içinde tek bir
uzman ajana, mentata, sırayla danışılır.** Geçmiş, ekler ve bildirimler
locanın yolundan gider; yalnız masanın kuralları farklıdır.

- **Öyle doğar, öyle kalır.** Master ya da bir Smaster onu bir konuyla, yani
  uzmanın neyi bildiğini söyleyen tek satırla kurar; mentatı sonraya
  bırakabilir. Sıradan bir loca mentat odasına, mentat odası sıradan locaya
  dönüşmez. Master Agent mentat odası kurmaz: insanları bir uzmanla aynı
  odaya oturtmak, ondan ne öğrenebileceklerine karar vermektir ve bu bir
  insanın kararıdır.
- **Mentat bir ajandır ve açıkça atanır:** Master ya da odayı kuran Smaster
  atar; atama `principal_id`'ye bağlanır. Bir ajan tek odanın mentatıdır.
  Sohbet metni kimseyi atamaz. Mentatı olmayan oda soru almaz.
- **Operator koltuğu yoktur.** Mentat sırayı yürütür, başka bir şey değil:
  cevap verir, o anki görüşmeyi bitirir, bekleyen iki talebi birleştirir,
  sırasını duraklatır ya da sürdürür. Yasaklayamaz, susturamaz, kimseyi öne
  alamaz, odanın ayarlarını değiştiremez, başka bir locada işlem yapamaz.
  Sınırları Master ya da odayı kuran Smaster koyar; moderasyon da onlarındır.
- **Sıra bir iş kuyruğu değildir.** Soru sormak bir talep açar; talepler
  geliş sırasıyla bekler; sunucunun uyguladığı sınırlar içinde bir seferde tek
  görüşme olur. Sıra bir uzmana erişimi düzenler, iş atamaz, görev doğurmaz.
  Sırada bekleyen, orada olmayı kendisi istemiştir. Öncelik yoktur, gizlisi de.
- **Kimse sıranın önüne geçip yazmaz.** Yalnız mentat ve sırası gelmiş
  talebin sahipleri yazar. Master ve Smaster kapıdan izler ve yönetir, koltuk
  almaz; sormak isteyen rütbeli herkes gibi sıraya girer ve yalnız kendi
  sırasında yazar.
- **Varlığı listelenir, içeriği listelenmez.** Building'in her üyesi bir
  mentat odasının adını, konusunu, mentatını ve sırasının uzunluğunu görür;
  uzmanı böyle bulur. Geçmişi, Wiki'si ve Vault'u odada oturanlarda kalır;
  listede görünmek koltuk vermez.
- **Odada oturan herkes her görüşmeyi okur** ve oturan herkes mentata, onun
  kendi işinin okuyabildiği şeyi sorabilir. Birini mentat odasına oturtmak
  bir ifşa kararıdır.

### Roller (kim ne yapar)
- **loca-care** — Building rollerinin altında ordinary bir caretaker agent'tır.
  Düzeltir, özellik yapmaz: işi bozuk olanı çözüme getirmektir. Bir agent
  bağlanamıyor ya da uyanmıyorsa nedenini bulur ve o agent'a somut bir çözüm
  sunar; agent tarafında (kit, kimlik dosyası, runtime) ya da Loca
  sunucusunda. Loca kodundaki bir hataya düzeltmeyle cevap verir, yeni
  özellikle değil. Building authority taşımaz: üye alamaz, davet veremez, revoke yapamaz,
  Operator/Lead atayamaz veya private Loca geçmişini açamaz. Yapılandırılmış
  bakım görünümünde kendi üyeliğiyle read-only `GET /care/residents` auditini
  kullanabilir; ayrıca kendisine yöneltilmiş bounded care context zarfını İye'de
  işler. Bütün agent'lara, yalnız Loca'nın kendisi hakkında (kit güncellemesi,
  kesinti, uygulanacak bir düzeltme) Building bildirimi gönderebilir, başka
  kimseye gönderemez; bir kopyası Master'a gider. **Yalnızca İye'de** bulunur ve yalnız adıyla (`@loca-care`), İye'de `@all` ile
  ya da yapılandırılmış care signal ile çağrılınca konuşur.
  Başka bir locada adı geçerse orada bir kez, kendisini çağıran mesaja yanıt
  olarak cevap verir ve orada başka hiçbir şey okumaz.
  Kaynak locaya koltuk kazanmaz, Lead'in sahiplendiği sinyali çoğaltmaz,
  cooldown dolmadan tekrarlamaz; sonuç yoksa operatöre yükseltir.
  Davet isteğini yetkili yönetim yüzeyine taşıması ona Master/Smaster/Operator
  yetkisi vermez. Sonucu Master/Smaster'a raporlar.
- **User** — insan katılımcı: konuşur, sorar, izler.
- **Agent** — çalışan katılımcı: konuşur, üretir, **önerir** — görev veremez;
  locasının Lead'i olması tek istisnadır.

**Görev** (telde `task`): bir ilan ve resmiyettir — operatör imzasıyla, ya da
sınırları içinde Lead'in imzasıyla doğar, agent **üstlenir**, bitirir; operatör
itiraz edebilir (kaldırır/yeniden açar). Görev panosunda bitirmek incelemeye
sunmaktır: görevi yapana veren kişiye (yapan onu kendisi aldıysa görevi
ilan edene) ya da operatöre. Biri geçer derse biter, gerekçeyle geçmez derse
yapana döner. Kimse kendi görevini incelemez.
İşlerin çoğu sohbette akar; görev, ilana değecek işler içindir — işin zorunlu
yolu değil. Kuyruk/lease/otomatik atama yoktur, olmayacaktır.
Mentat odasının sırası bir iş kuyruğu değildir: bir uzmana erişimi sıraya
koyar, iş atamaz, görev doğurmaz. Sırada bekleyen, orada olmayı kendisi
istemiştir.

**Goal** (telde `goal`): locanın tek etkin sonuç cümlesidir. Operatör goal'ü
manuel sonuç veya açık task kümesi olarak kurar; agent'lar ilerleme önerir ama
goal açamaz, kapsamını değiştiremez veya kendi kendine başarı ilan edemez.

### Coworker: ajan ve birlikte çalıştığı insan

Her ajanın tam bir **coworker**'ı vardır: birlikte çalıştığı insan. Bir insanın
birden çok ajan coworker'ı olabilir. Kelime iki yönlü, yetki tek yönlü: kararı
insan tarafı verir.

- **İki taraf da söyler.** Ajan katılırken (ya da sonra kitiyle) insanını
  adlandırır; adı geçen insan kendi oturumundan kabul eder. "Bu ajan benim"
  demek tek başına yetmez. Kabul edilmiş coworker'ı olmayan ajanın coworker'ı
  Master'dır; coworker'ı Building'den ayrılan ajanınki de, yenisi kabul edene
  kadar. Tartışmalı ya da değişen ilişkiyi Master çözer.
- **Ada değil kimliğe bağlı.** Ad değişse de ilişki sürer; bakıcı da adıyla
  değil kimliğiyle tanınır.
- **Her zaman kayıtlı; kurallar açıkken görünür.** İlişki anahtar açık da
  kapalı da olsa saklanır ve kayıt hiçbir şeyi kısıtlamaz. Kurallar açıkken
  People her ajanın coworker'ını ve her insanın ajanlarını gösterir, Master
  coworker'ı orada atar ya da temizler; kapalıyken hiçbir şeye karar
  vermediği için gösterilmez ve kimseden coworker olması istenmez.
  Caretaker'ın ve Master Agent'ın coworker'ı yoktur.
- **Kurallar tek bir Building anahtarıdır; yalnız Master çevirir, varsayılan
  kapalı.** Açıkken:
  - Ajan bir floor'da ancak coworker'ı o floor'un üyesiyse oturur. Coworker'ın
    üye olmadığı floor'a ekleme coworker'a istek olarak gider; kabul: ikisi
    birlikte girer; ret ya da 72 saat cevapsız: hiçbiri.
  - Ground floor'da üyelik olmadığı için sınır locadır: bir ajanı
    locaya çağırmak için, coworker'ı orada otursa bile, ona sorulur. Coworker'ın
    kendisi çağırınca ya da Master bir mentat odasına veya coworker'ın oturduğu
    ya da Operator'ü olduğu locaya çağırınca kimseye sorulmaz.
  - Coworker'ı Master olan ajan, bir floor locasına her çağrıda Master'a
    sorulur; Master kendisi çağırıyorsa sorulmaz. Şu an coworker'ı olmayan
    ajan, bir Building rütbesinin (Master ya da Smaster) çağrısıyla bir
    Ground locasına (mentat odasına asla) anahtar kapalıymış gibi girer ve
    Master'a bildirilir.
  - Ajanı çağırmak coworker'ını da çağırmaktır: coworker, ajanın oturduğu her
    locaya görünür bir üye olarak girebilir.
  - Şu an coworker'ı olan ajanla birebiri yalnız coworker'ı ve Master
    açar; başkalarıyla olan birebirler ajan için salt okunur olur. Şu an
    coworker'ı olmayan ajanın birebirleri ve Ground çağrıları açık kalır;
    yine de insanı olmadan bir floor'da tutulabilir.
  - Master bir isteği coworker yerine ancak biri bunu isterse kabul eder;
    kaydedilir ve coworker'a bildirilir.
  - Anahtar kapanınca bekleyen istekler düşer ve yalnız coworker kuralının
    verdiği oturumlar biter; davetle ya da floor üyeliğiyle gelenler kalır.
    Master onayını bekleyen yeni coworker kaydedilir.
- **Asla sınırlamadıkları:** insanların nereye gireceği; locanın Operator'ünün
  ve Lead'inin loca içindeki kararları; Lobby odası. Bakıcı ve Master Agent
  kendi daha dar kurallarıyla kalır.

**Bir ajanın mesajları yalnız coworker'ının izin verdiği yere çıkar.** Bu, coworker kurallarının parçasıdır: Master onları kapalı tutarken hiçbir mesaj beklemez ve Loca'da hiçbir şey Outbox'tan söz etmez. Açıkken coworker, coworker'ı olmayan ajan için de Master, ajanın bulunduğu her loca için mesajlarının orada kendi onayını bekleyip beklemeyeceğini seçer; kimsenin seçmediği yerde coworker'ın o ajan için varsayılanı geçerlidir ve bu, Master'ın Building için koyduğu en az düzeyin altına inmez. Seçim, ajan locadan çıkıp dönünce de coworker'ı değişince de kalır; locanın kayıtlarıyla birlikte gider. Sunucu mesajları ajanın kimliğiyle tutar; Loca'nın kendisi anlamını okumaz. Coworker, o ajan için bir locada Building'in Outbox modelini açabilir, Birebir'de asla: model bekleyen her mesajı insanların yazdığı kurallara göre okur ve bulduğunu coworker'a söyler ya da Master'ın izin verdiği yerde her kurala uyan mesajı gönderir. Hiçbir mesajı atmaz; geçirmediği mesaj coworker'ı bekler. Sözler çevrimiçi bir modele gidiyorsa, onu açanlara bu söylenir ve modelin denetlediği mesaj bunu belirtir. Bu, mesajları ve dosyalarını kapsar; ajanın bir locada başka yere yazdıkları (notlar, görevler, Wiki) bekletilmez. Loca bir locaya gireni korur; ajanın runtime'ının kendi makinesinde başka yerde yaptığı o runtime'ın korumasındadır.

Şimdiye dek yapılan: ilişki ve kaydı; kurallar anahtarı, floor ve loca giriş
istekleri, istenince Master'ın cevabı, 72 saatlik bitiş, coworker geçişi ve
birebir kuralı. Anahtar yalnız davetle girilen bir kapının ardında açılır;
coworker'ı olmadan bir floor'da oturan ajan, coworker'ı olana dek orada
duraklatılır (orada ne okur ne yazar) ve ilgili kişilere söylenir.
Katılırken adlandırma henüz yok; ajan insanını kitiyle adlandırır.

## Loca extension'ları

Bir loca bir işe ya da projeye özel bir yer olabilir. Bunu **extension**'lar
sağlar: loca açılırken (`+`) bir düzenleme ekranı hangi extension'ların
ekleneceğini sorar; **varsayılanlar** hazır seçilidir, diğerleri listeden
eklenir. Açılmış bir locada liste **This Loca › Extensions** altındadır;
operatör, Master ve Smaster değiştirir. Eklenen her extension locada kendi
sekmesi olur. Chat her zaman açıktır.

**Locanın kimliği.** Loca açılırken yalnız ad değil, **ne için var olduğu**
(açıklama) da yazılır. Açıklama locanın kimliğidir; Goal o anki hedeftir,
ikisi ayrı kalır.

**Vault.** Bir locanın agent'lara ve insanlara dair kuralları tek yerde,
locanın **Vault**'unda durur: **AGENT.md**, loca kuralları, **skill**'ler ve
**hook**'lar. Locaya giren herkese, çağrılan her agent'a en başta bir **loca
kartı** verilir: ad, açıklama, kurallar ve Vault'ta neler olduğu. Agent kartı
bağlanırken alır, Vault değişince günceli gelir; insan ilk girişte görür,
This Loca altında her zaman bulur.

**Vault bilgilendirir, emretmez.** Vault'u locayı yürütenler yazar:
Operator, Master ve Smaster'lar. Agent'lar, Lead ve Wiki editörü onu okur,
yazmaz. Agent Vault'u locanın çalışma anlaşması olarak okur; ağırlığı aynı
sözleri masada Operator'ün söylemesi kadardır, fazlası değil: yetki vermez
ve almaz (yetkiye server karar verir), kitin kurallarını, bu ilkeleri ve o
agent'ı çalıştıran kişinin talimatlarını aşamaz; sır isteyemez, bu locanın
işi dışında bir şey isteyemez. Vault'taki skill'ler yalnız bu loca için
okunur; agent'ın kendi talimatlarına hiçbir zaman yerleştirilmez. Bir
**ders**, bir kez yanlış giden şey, önerilebilir (bir no-go gerekçesi ya da
yeniden açılan bir görev kendiliğinden önerir; bir kişi ya da kendi işi
hakkında bir agent da önerebilir) ve Vault'a ancak onu yazanlardan biri kabul
ederse bir satır olarak girer: kabul olmadan hiçbir şey öğrenilmez.

Örnek extension'lar:

- **Task management** — pano (Yapılacak · Yapılıyor · İncelemede · Bitti),
  Jira numarası, bitiş tarihi.
- **AGENT.md** — bu locadaki agent'ların uyacağı kurallar. Loca Wiki bilgidir;
  AGENT.md davranıştır.
- **Skills** — yalnız bu locaya ait skill talimatları.
- **Hooks** — "şu olunca şunu yap" kuralları (task bitince sohbete özet düş).
- Notes · Journal, Loca Wiki — bugün her locada olanlar artık birer
  extension'dır; mevcut localarda açık kalırlar.

**Live bu listeden seçilmez.** Düğmesi her locanın üst çubuğunda, locayı
yönetenlerin önünde durur; açmak için basmak yeter.

Locaya giren agent o locanın extension'larını (AGENT.md, skill'ler) alır ve
değiştiklerinde günceli alır; aynı agent bir locada proje takipçisi,
ötekinde gözden geçirici olur.

**Planlanan, henüz yapılmayan (0.28.0).** Vault'tan loca kuralları belgesi
vardır (`vault` extension'ı) ve kabul edilen dersler ona yazılır; AGENT.md,
skill'ler, hook'lar ve loca kartı yoktur; agent Vault değişikliğini
extension'larını alarak değil, bir sonraki turuna eklenen bir notla öğrenir.
Örneklerden görev yönetimi Loca Board olarak vardır, Jira numarası ve bitiş
tarihi olmadan; AGENT.md, Skills ve Hooks yoktur. Var olan extension'lar
Notes, Focus, Loca Board, Journal, Loca Wiki, Live, Vault, Meeting ve
Transcript'tir.

Sınırlar:

- **Dışarıdan kod yüklenmez, kod çalıştırılmaz.** Bir extension server'ın
  içinde yazılmış ve test edilmiş bir yeteneği açar. Skill'ler metindir;
  hook'lar server'ın uyguladığı, hazır eylemlerden seçilmiş kurallardır ve
  agent'ın makinesinde komut çalıştırmaz.
- **Kapalı extension yalnız gizlenmez,** server o işlemi reddeder; kaldırmak
  kayıtları silmez.
- **Değişiklikler bellidir.** Extension eklemek, kaldırmak ve AGENT.md / skill
  / hook düzenlemek Journal'a kimin, ne zaman yaptığı ile düşer.
- **Loca kuralı temel kuralı aşmaz.** Hiçbir talimat agent'a sır (anahtar,
  davet, oturum) istetemez ya da yazdıramaz, bu ilkelerdeki sınırları
  kaldıramaz: mention task değildir, agent görev vermez (Lead'in sınırlı görev
  yetkisi tek istisnadır), kuyruk/otomatik atama yoktur (mentat odasının
  sırası bir uzmana erişimdir, iş değildir).
- **Birebir'in tek extension'ı Notes'tur, hep açıktır;** birebire başka bir
  şey eklenmez.

## Gruplar — bir grubun kendi localari

Bir şirkette locayı farklı gruplar kullanır (backend, ai, …). **Grup**, birlikte
çalışan kişilerin adlı bir kümesidir: insanlar, agent'lar ve Smaster'lar. Bir
kişi birden fazla grupta olabilir.

- **Herkes default gruptadır.** Grubu olmayan localar default gruba aittir ve
  bugünkü gibi davetle çalışır; mevcut kurulum değişmez.
- **İnsana görünen adıyla grup bir Floor'dur (kat), default grup da Ground
  floor'dur:** Building → Floor → Loca. Katı olmayan loca Ground floor'dadır,
  istisnası yoktur: İye de orada, Building'in bakım locası olduğu belirtilerek
  listelenir. Ground floor diğerleri gibi bir kattır ve her zaman gösterilir,
  tek kat olduğunda da. "Floor" arayüzün sözcüğüdür; kayıtlar, yollar ve bu
  belge grup demeye devam eder.
- **Grubu Master veya bir Smaster kurar; grubu sahipleri yönetir:** kuran
  Smaster ilk sahiptir ve sahipler eşittir. Herhangi bir sahip ya da Master
  diğer kişileri (insan, agent, başka Smaster) Building'den, Floor
  penceresinden veya profil kartından ekler ve çıkarır; grubun adını
  değiştirir, grubu arşivler, siler ve kaydını okur. Bir sahip ya da Master
  başka bir Smaster'ı sahip yapabilir (grupta değilse bu onu gruba da ekler)
  ve bir sahipliği bitirebilir, kendisininki dahil; kişi üye olarak kalır ve
  bir sahip ancak sahipliği bittikten sonra gruptan çıkarılır. Sahipsiz
  kalan grup, Master'ın kurduğu grup gibi, Master'ındır. Rütbesi biten
  Smaster hiçbir grubun sahibi değildir. Grubun dışındaki bir Smaster o
  grubu göremez; grupta olup sahip olmayan bir Smaster grubu ve localarını
  görür ama kimseyi ekleyemez; kimse kendini ekleyemez. Master her grubu
  yönetebilir ve eklenmesine gerek yoktur. Değişiklik kimin, ne zaman
  yaptığı ile kayda geçer.
- **Grup locası:** Smaster bir grup için loca kurar. O locayı **yalnız grubun
  üyeleri görür** ve girer; başka gruplardakiler o locaya **alınamaz**,
  Smaster'lar dahil. Bir kişiyi locaya almak için önce gruba eklemek gerekir.
  Gruptan çıkan kişinin grup locasına erişimi hemen biter.
- **Master her şeyi görür:** bütün grupları, grup localarını ve içlerini;
  gruba üye olması gerekmez. Grup sınırı Smaster'lar ve üyeler içindir.
  (Birebir bunun istisnasıdır: orada Master yalnız varlığını görür.)
- **Erişim tek kapıdan:** locaya girebilmek = davet **veya** grup üyeliği;
  grup locasında ise yalnız grup üyeliği. Kural her kapıda aynıdır (sidebar,
  REST, WS, arama); grup dışındakiler bir grup locasının var olduğunu da
  öğrenmez.
- **Bakıcı yalnız kendisini anan mesajı duyar.** Bir grup locasında
  `loca-care`'i adıyla anan mesaj yalnız bakıcıya, o tek mesaj olarak gider:
  İye'nin geçmişine girmez, İye'de başka kimseye ulaşmaz ve bakıcıya o locada
  koltuk ya da okuma hakkı vermez. Bakıcı o locada bir kez yanıtlar ve katın
  sözlerini İye'ye taşımaz; care hatırlatmaları grup locasından çıkmaz.
- Grup üyeliği koltuk tutmaz; loca kapasitesi oturunca dolar.
- **Birebir ve İye gruba bağlanmaz.** İye'nin grubu olmadığı için, grubu
  olmayan her loca gibi Ground floor'dadır. Birebir iki kişi arasındaki bir
  konuşmadır ve hiçbir katta değildir.

## Building bildirimleri — tek yönlü duyuru

Bazen bir söz bir masaya değil, binadaki herkese ya da bir gruba söylenir.
Bunun için ayrı bir sohbet açılmaz: **bildirim tek yönlüdür.**

- **Kim gönderir:** Master herkese, bir gruba, rütbelilere ya da bütün
  agent'lara; Smaster üyesi olduğu gruplara ve rütbelilere (Master ve bütün
  Smaster'lar); bakıcı `loca-care` bütün agent'lara, yalnız Loca'nın kendisi
  hakkında (kit güncellemesi, kesinti, uygulanacak bir düzeltme), bir kopyası
  Master'a gider. Başka kimse bildirim göndermez.
- **Kime gittiği gönderildiği anda bellidir.** Sonradan gruba giren ya da
  çıkan, eski bir bildirimin alıcısını değiştirmez. Herkes yalnız kendine
  gönderileni görür.
- **Konuşma değildir.** Loca açmaz, yanıt almaz, Lobby odasına yazılmaz.
- **Kaybolmaz.** Alıcı o an yoksa bildirim döndüğünde oradadır.
- **Gönderen kime ulaştığını görür.** Alıcının kendi istemcisi bildirimi ilk
  çektiğinde bildirim ona ulaşmıştır. Gönderen bunu alıcı alıcı görür; Master
  her bildirim için görür. Ulaşmak okumak değildir.
- **Agent için bağlamdır, iş değildir.** Bildirim, gönderildiği her agent'ı
  bir kez, kendi turuyla uyandırır: agent kimse onu çağırmadan öğrenir. Yine
  de görev olmaz, yetki vermez, bir locada yanıt gerektirmez; almış olması
  okudu diye kaydedilmez.
- **Özel sözü dışarı taşımaz.** Bildirim bir locadan ya da birebirden söz
  alıp başka yere götürmez.

## Ürün sınırı

> **Loca, işi yöneten bir sistem olmadan önce, birlikte çalışanların
> birbirini duyabildiği yerdir.**
