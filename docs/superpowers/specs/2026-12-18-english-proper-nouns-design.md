# 英文專有名詞與自動大小寫

## 目的

中英混打時，taiwan、japan、america 等字不會被判斷為英文。原因是 `english.txt` 由 SCOWL 產生時只保留全小寫的字，專有名詞全被濾掉。
另外，字首固定大寫的字（以及寫法固定的品牌與縮寫）即使用全小寫輸入，也應該輸出正確的寫法，例如 taiwan → Taiwan、iphone → iPhone。

## 目標

- `english_extra.txt` 補上常用專有名詞：國家與地區、台灣縣市與主要城市、各國主要城市、洲、語言與國籍、星期、月份。
- `english_extra.txt` 的每一行改為記錄「正確寫法」，例如 `Taiwan`、`iPhone`、`API`、`git`。
- 英文字全用小寫輸入時，候選與送出的文字改為詞表上的寫法；輸入時用了任何大寫字母（按 Shift），照輸入的原樣。

## 非目標

- 不改 `english.txt`（SCOWL）的內容與產生方式。
- 不處理多個字組成的名稱（New York、Hong Kong）；只收單一個字。
- 不改使用者記住的英文字（`ChosenWords`），它仍然存小寫。

## 反目標（做了反而壞事）

- 一般英文也有的字不能被轉成大寫：march、may、august、china、turkey、polish、guinea 等已在 `english.txt` 中的字，不加進專有名詞，維持小寫。以測試保證 `english_extra.txt` 中含大寫的字都不在 `english.txt` 裡。
- 程式與檔案常用的小寫字不轉大寫：git、npm、vim、ssh、json、html、css、sql、xml、yaml、pdf、png、jpg、gif、svg、txt、exe、http、https、ftp、io、os、ps、cmd、int、img、msg、ok、btw、wtf、www、app、bot、wifi 等維持原樣。
- 補進的專有名詞不能讓輸入中文時更常被誤判為英文。以 `examples/instant_eval --mixed` 比較修改前後的誤判率與夾在中文間英文字的辨識率。

## 方案

1. **（採用）`english_extra.txt` 記錄正確寫法**：同一個檔案，依小寫排序，查詢時不分大小寫，新增函式取得正確寫法。符合「補到 english_extra.txt」的要求，資料只有一份。
2. 另開 `english_names.txt` 只放大小寫固定的字：要多維護一個檔案，且品牌縮寫會與 `english_extra.txt` 重複。
3. 在程式內用表格記錄大小寫：資料與詞表分離，容易漏改。

## 設計

### 詞表

- `english_extra.txt` 每行一個字，寫成正確的大小寫；依 ASCII 小寫後的結果排序，不重複。
- `english.txt` 維持全小寫。
- 測試改為：`english.txt` 全小寫且排序；`english_extra.txt` 依小寫排序、只含 ASCII 字母、長度至少 2；`english_extra.txt` 中含大寫的字，其小寫不在 `english.txt` 中。

### `src/editor/english.rs`

- `first_from` 的比較改為不分大小寫（逐位元組轉小寫比較，不配置記憶體）。
- `is_word`、`is_prefix` 行為不變，只是能處理 `english_extra.txt` 的大寫行。
- 新增 `canonical(text: &str) -> Option<&'static str>`：回傳詞表中與 `text` 不分大小寫相同的字的寫法。

### 輸出寫法（`src/editor/instant_english.rs`、`src/editor/instant.rs`）

- 組字區（`mixed.symbols`、`com`）保留使用者打的字，不改寫法。確認過的英文字會被 `typed()` 還原成按鍵，若在組字區改成大寫，就分不出哪些大寫是按 Shift 打的（例如按 Shift 打的 `Google` 退格後會變成中文）。
- 新增 `in_usual_case(text: &str) -> String`：文字是單一個全小寫英文字（半形或全形）且詞表有不同寫法時，換成詞表寫法並維持全形／半形。
- 只在顯示與送出的地方套用：`convert_from()` 產生的每個詞、`leading_entry()` 的片段、`instant_view()` 的組字區文字。候選、確認的文字與送出的文字都來自這些地方。
- 判斷「是否為英文」的邏輯（`english_split.rs`）不變。

### 要補的字（實作時整理，最後以測試與 eval 檢查）

- 國家與地區：Taiwan、Japan、America、Korea、Canada、Germany、France、England、Britain、Italy、Spain、Russia、India、Australia、Vietnam、Thailand、Singapore、Malaysia、Indonesia、Philippines、Mexico、Brazil、Argentina、Egypt、Israel、Iran、Iraq、Netherlands、Sweden、Norway、Finland、Denmark、Switzerland、Austria、Belgium、Ukraine、Poland（polish 為一般字，Poland 不是）、Greece、Portugal、Ireland、Scotland、Zealand、Mongolia、Nepal、Pakistan、Cambodia、Myanmar、Macau、Hawaii、USA、UK、EU 等。
- 台灣地名：Taipei、Taichung、Tainan、Kaohsiung、Hsinchu、Taoyuan、Keelung、Yilan、Hualien、Taitung、Pingtung、Chiayi、Changhua、Miaoli、Nantou、Yunlin、Penghu、Kinmen 等。
- 各國城市：Tokyo、Osaka、Kyoto、Seoul、Busan、Beijing、Shanghai、London、Paris、Berlin、Rome、Madrid、Moscow、Sydney、Melbourne、Toronto、Vancouver、Chicago、Boston、Seattle、Bangkok、Manila、Jakarta、Dubai 等。
- 洲：Asia、Europe、Africa、Antarctica、Oceania。
- 語言與國籍：English、Chinese、Japanese、Korean、Taiwanese、American、Canadian、German、Spanish、Italian、Russian、Thai、Vietnamese、Indonesian、Mandarin、Cantonese、Hokkien、Hakka 等（French 已在一般字中，維持小寫）。
- 星期：Monday 到 Sunday。
- 月份：January、February、April、June、July、September、October、November、December（March、May、August 為一般字，維持小寫）。
- 已有的品牌與縮寫改寫法：AI、AirDrop、AirPods、AirTag、Airbnb、Alexa、Alibaba、Amazon、AMD、API、APK、Arduino、ASCII、ASUS、ATM、AWS、BBQ、BBS、Bluetooth、BMW、Canva、CDN、CEO、CFO、ChatGPT、Chromebook、Claude、CLI、CMS、CNN、Copilot、CPU、CRM、CSV、CTO、DIY、DNA、Dropbox、DVD、eBay、ETF、Facebook、FAQ、FedEx、Figma、Firebase、Firefox、FPS、Gemini、GitHub、GitLab、Gmail、Google、GPS、GPT、GPU、GUI、HDMI、iCloud、IDE、IKEA、iMac、Instagram、Intel、iOS、iPad、iPhone、iPhones、ISP、Java、JavaScript、Kotlin、KPI、Kubernetes、LAN、LCD、Lenovo、LinkedIn、Linux、LLM、MacBook、macOS、MATLAB、Microsoft、Minecraft、MongoDB、MRI、MVP、MySQL、NAS、NBA、Netflix、NFT、Nintendo、NLP、NVIDIA、OneDrive、OneNote、OpenAI、OPPO、PayPal、Photoshop、Pinterest、PowerPoint、PowerShell、PyTorch、QR、Quora、Reddit、RPG、SaaS、Samsung、SDK、SEO、Shopee、Siri、Skype、SMS、Spotify、SQLite、SSD、Starbucks、Taobao、TensorFlow、Tesla、TikTok、Toyota、Trello、TSMC、TV、Uber、Ubuntu、UI、Uniqlo、URL、URLs、USB、UX、VirtualBox、VPN、WeChat、WhatsApp、Wikipedia、WordPress、Xbox、Xcode、Yahoo、YouTube、YouTuber、YouTubers。其餘維持小寫。

## 驗證

- 單元測試：taiwan、japan、america 單獨輸入時為第一候選且顯示為 Taiwan、Japan、America；`i love taiwan` 的第一候選為 `i love Taiwan`；`iphone` 顯示 iPhone；`TAIWAN`、`Taiwan` 照輸入；`march`、`may` 維持小寫；`git` 維持小寫。
- `cargo test` 全部通過。
- `instant_eval --mixed` 在修改前後各跑一次，中文誤判為英文的比例不得明顯上升；若上升，移除造成誤判的短字。

## 留給實作者決定

- 專有名詞清單的最終內容（以上為草案），以反目標與 eval 結果為準。
