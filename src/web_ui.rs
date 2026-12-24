pub const INDEX_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="theme-color" content="#0f1115">
<title>Rust-OS · ESP32</title>
<style>
:root{color-scheme:dark;--bg:#0f1115;--panel:#171b22;--line:#29313c;--cyan:#00e5ff;--muted:#92a0ae;--green:#66e3a4}*{box-sizing:border-box}body{margin:0;background:radial-gradient(ellipse at 80% -15%,#103039 0,transparent 45%),var(--bg);color:#edf5fa;font:15px system-ui,sans-serif}.wrap{max-width:980px;margin:auto;padding:24px 16px}.top{display:flex;justify-content:space-between;align-items:center;gap:16px;flex-wrap:wrap}.brand{display:flex;align-items:center;gap:12px}.mark{width:42px;height:42px;border:1px solid #176b78;border-radius:13px;display:grid;place-items:center;color:var(--cyan);font-weight:800;font-family:monospace}.eyebrow{color:var(--cyan);font:12px monospace;letter-spacing:.16em;text-transform:uppercase}h1{font-size:23px;margin:2px 0}p{color:var(--muted);margin:7px 0}.badge{border:1px solid #245441;border-radius:99px;padding:8px 12px;color:var(--green);font:12px monospace}.hero{margin:20px 0 14px;padding:18px;border:1px solid var(--line);border-radius:16px;background:linear-gradient(120deg,#141d24,#151920);display:flex;justify-content:space-between;align-items:center;gap:14px}.hero strong{font:20px monospace}.hero small{color:var(--muted)}.grid{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:12px}.card{border:1px solid var(--line);border-radius:14px;background:var(--panel);padding:16px;margin:12px 0}.label{color:var(--muted);font-size:12px;text-transform:uppercase;letter-spacing:.12em}.value{margin-top:12px;font:22px ui-monospace,monospace;overflow-wrap:anywhere}.unit{font-size:13px;color:var(--muted)}.footer{margin-top:18px;padding:12px;color:var(--muted);font-size:12px;border-top:1px solid var(--line)}.dot{display:inline-block;width:8px;height:8px;background:var(--green);border-radius:50%;margin-right:7px}.error{color:#ff8e8e}.tabs{display:flex;gap:7px;overflow:auto;margin:18px 0}.tabs button,button{padding:10px 13px;border:1px solid #176b78;border-radius:9px;background:#12242a;color:#00e5ff;font:13px monospace;cursor:pointer}.tabs button.active{background:#16404a}.field{width:100%;padding:10px;background:#0f1115;border:1px solid var(--line);border-radius:8px;color:#edf5fa}.row{display:flex;gap:8px;flex-wrap:wrap;margin:10px 0}.row>*{flex:1;min-width:130px}pre{white-space:pre-wrap;overflow-wrap:anywhere;max-height:330px;overflow:auto;background:#0b0d11;border:1px solid var(--line);padding:12px;border-radius:8px;color:#bcecf0}label{display:block;color:var(--muted);font-size:12px;margin:8px 0 4px}@media(max-width:560px){.grid{grid-template-columns:1fr}.hero{align-items:flex-start;flex-direction:column}.value{font-size:20px}}
</style>
</head>
<body>
<main class="wrap">
<header class="top"><div class="brand"><div class="mark">R</div><div><div class="eyebrow">Embedded system / local</div><h1>Rust-OS · ESP32</h1></div></div><div class="badge"><span class="dot"></span>LOCAL DEVICE</div></header>
<section class="hero"><div><div class="eyebrow">Network ready</div><p>Use only on the trusted device setup network.</p></div><div><strong>ESP32-RustOS</strong><br><small>http://192.168.4.1</small></div></section>
<section class="card"><div class="label">Local pairing</div><p>On a WPA2-protected AP, pair with the AP password. The server returns an HttpOnly/SameSite session cookie; no UART copy is required. The UART token remains a fallback.</p><div class="row"><input id="pairPin" class="field" type="password" autocomplete="off" placeholder="AP password / local dev PIN"><button id="pairSession" type="button">Pair this browser</button><button id="disconnectSession" type="button">Disconnect session</button></div><div class="row"><input id="token" class="field" type="password" autocomplete="off" placeholder="Optional 32-character legacy token"><button id="saveToken" type="button">Use legacy token</button><button id="clearToken" type="button">Forget credentials</button></div><div id="authMessage" class="footer">Checking access mode…</div><div id="sessionCountdown" class="footer">No session timer started in this browser.</div></section>
<nav class="tabs" aria-label="Sections"><button class="tab active" data-page="dashboard">Dashboard</button><button class="tab" data-page="wifi">Wi-Fi</button><button class="tab" data-page="terminal">Terminal</button><button class="tab" data-page="device">Device Probe</button><button class="tab" data-page="bt">BT Status</button></nav>
<section id="dashboard" class="page"><div class="grid"><article class="card"><div class="label">Uptime</div><div id="uptime" class="value">—</div></article><article class="card"><div class="label">Free heap</div><div id="heap" class="value">—</div></article><article class="card"><div class="label">Minimum free heap</div><div id="minheap" class="value">—</div></article><article class="card"><div class="label">Chip</div><div id="chip" class="value">ESP32</div></article><article class="card"><div class="label">Access point</div><div id="ssid" class="value">ESP32-RustOS</div></article><article class="card"><div class="label">Connected clients</div><div id="clients" class="value">—</div></article></div><div class="row"><button id="refresh">Refresh stats</button><button id="reboot">Reboot device</button><button id="pollToggle" type="button" aria-pressed="true">Pause telemetry polling</button></div><div id="status" class="footer">Loading system stats…</div></section>
<section id="wifi" class="page" hidden><article class="card"><div class="label">Wi-Fi status</div><button id="wifiStatus">Refresh status</button><pre id="wifiStatusOut">Status requires wifi-sta build and session token.</pre></article><article class="card"><div class="label">Scan networks</div><button id="wifiScan">Scan (bounded)</button><pre id="wifiScanOut">No scan requested.</pre></article><article class="card"><div class="label">Connect STA / APSTA</div><p>Connecting requires explicit confirmation. APSTA keeps setup access available.</p><form id="wifiForm"><label for="ssidInput">SSID</label><input id="ssidInput" class="field" maxlength="32" required><label for="passwordInput">Wi-Fi password</label><input id="passwordInput" class="field" type="password" maxlength="63" autocomplete="new-password"><div class="row"><button type="submit">Connect</button><button id="wifiClear" type="button">Clear saved credentials</button></div></form><pre id="wifiConnectOut">Not connected.</pre></article></section>
<section id="terminal" class="page" hidden><article class="card"><div class="label">Allowlisted terminal · no arbitrary shell</div><pre id="termOut">Enter a permitted command below.</pre><form id="termForm" class="row"><input id="termInput" class="field" maxlength="128" autocomplete="off" placeholder="help, status, heap, wifi, netif, gpio, bt, reboot confirm"><button>Send</button></form><button id="termHistory">Load command history</button><pre id="termHistoryOut">History not loaded.</pre></article></section>
<section id="device" class="page" hidden><article class="card"><div class="label">Read-only device probe</div><button id="deviceRefresh">Load device diagnostics</button><pre id="deviceOut">Feature-gated endpoint.</pre></article></section>
<section id="bt" class="page" hidden><article class="card"><div class="label">Bluetooth status</div><button id="btRefresh">Refresh BT status</button><pre id="btOut">BLE remains preflight-only; no host is started.</pre></article></section>
</main>
<script>
'use strict';
const $=selector=>document.querySelector(selector);
const tokenKey='rustos-session-token';
$('#token').value=sessionStorage.getItem(tokenKey)||'';
let sessionUntil=0;

function requestHeaders(extra={}){
  const headers=new Headers(extra);
  const token=sessionStorage.getItem(tokenKey);
  if(token)headers.set('X-RustOS-Token',token);
  return headers;
}
function explainStatus(status){
  return ({401:'Unauthorized: the management session may have expired; pair again or provide the optional UART token.',403:'Forbidden: management credentials are missing/invalid or the AP host/origin check failed.',413:'Request body exceeds the endpoint limit.',415:'Unsupported media type; use application/json.',429:'Rate limited; wait for the cooldown before retrying.',503:'Service unavailable; the feature may be disabled or BLE is preflight-only.'})[status]||('HTTP '+status);
}
async function request(url,options={}){
  const {timeoutMs=8000,...fetchOptions}=options;
  const controller=new AbortController();
  const timeout=setTimeout(()=>controller.abort(),timeoutMs);
  try{
    const response=await fetch(url,{cache:'no-store',credentials:'same-origin',...fetchOptions,signal:controller.signal,headers:requestHeaders(fetchOptions.headers||{})});
    const text=await response.text();
    let data;
    try{data=JSON.parse(text)}catch(_){data={error:text||'Non-JSON response'}}
    if(!response.ok)throw Error(explainStatus(response.status)+(data.error?': '+data.error:''));
    return data;
  }catch(error){
    if(controller.signal.aborted)throw Error('Request timed out after '+timeoutMs+' ms.');
    if(error instanceof TypeError)throw Error('Network request failed; check that this device is still connected to ESP32-RustOS.');
    throw error;
  }finally{clearTimeout(timeout)}
}
function show(selector,value){$(selector).textContent=String(value)}
function showJson(selector,value){show(selector,JSON.stringify(value,null,2))}
function showError(selector,error){show(selector,error.message)}
async function refreshSecurityStatus(){
  try{
    const status=await request('/api/security/status');
    if(status&&typeof status==='object'){
      if(status.access_mode==='open-ap-locked')show('#authMessage','Mode: open-ap-locked. Management endpoints stay locked; rebuild with WPA2 RUSTOS_AP_PASSWORD to enable pairing.');
      else if(status.access_mode==='pin-session')show('#authMessage',status.session_ready?'Mode: pin-session. A pairing session exists; pair this browser if needed.':'Mode: pin-session. Enter the AP password/PIN above to pair without UART.');
      else if(status.access_mode==='token-required')show('#authMessage',status.token_ready?'Mode: token-required. Copy the 32-hex legacy token only if pairing is unavailable.':'Mode: token-required, but no boot token is ready.');
      else show('#authMessage','Unknown management access mode.');
    }else show('#authMessage','Security status response was invalid.');
  }catch(error){showError('#authMessage',error)}
}
function formatBytes(value){const bytes=Number(value)||0;return bytes>=1048576?(bytes/1048576).toFixed(2)+' MiB':(bytes/1024).toFixed(1)+' KiB'}
$('#pairSession').onclick=async()=>{
  const pin=$('#pairPin').value;
  if(pin.length<8||pin.length>63){show('#authMessage','AP pairing PIN must contain 8 to 63 characters.');return}
  try{
    await request('/api/auth/pair',{method:'POST',headers:{'Content-Type':'text/plain'},body:pin});
    $('#pairPin').value='';
    sessionUntil=Date.now()+30*60*1000;
    show('#authMessage','Paired for this browser session. The HttpOnly session cookie is active.');
  }catch(error){show('#authMessage','Pairing failed: '+error.message)}
};
$('#disconnectSession').onclick=async()=>{
  try{
    await request('/api/auth/disconnect',{method:'POST'});
    sessionUntil=0;
    sessionStorage.removeItem(tokenKey);
    $('#token').value='';
    show('#authMessage','Management session disconnected.');
  }catch(error){show('#authMessage','Disconnect failed: '+error.message)}
};
$('#saveToken').onclick=()=>{
  const token=$('#token').value.trim();
  if(!/^[0-9a-f]{32}$/.test(token)){sessionStorage.removeItem(tokenKey);$('#authMessage').textContent='Token must contain exactly 32 lowercase hexadecimal characters.';return}
  sessionStorage.setItem(tokenKey,token);$('#authMessage').textContent='Token saved for this browser tab session only.';
};
$('#clearToken').onclick=()=>{sessionStorage.removeItem(tokenKey);$('#token').value='';$('#authMessage').textContent='Session token forgotten.'};
document.querySelectorAll('.tab').forEach(button=>button.onclick=()=>{document.querySelectorAll('.tab').forEach(tab=>tab.classList.remove('active'));button.classList.add('active');document.querySelectorAll('.page').forEach(page=>page.hidden=true);$('#'+button.dataset.page).hidden=false});
let pollingPaused=false;
let refreshInFlight=false;
async function refresh(manual=false){
  if(refreshInFlight||(pollingPaused&&!manual))return;
  refreshInFlight=true;
  try{const stats=await request('/api/stats');show('#uptime',stats.uptime);show('#heap',formatBytes(stats.free_heap_bytes)+' free');show('#minheap',formatBytes(stats.min_free_heap_bytes)+' watermark');show('#chip','ESP32 · rev '+stats.chip_revision+' · '+stats.cores+' cores');show('#ssid',stats.ap_ssid);show('#clients',stats.ap_clients+' connected');show('#status','Live · updated '+new Date().toLocaleTimeString())}catch(error){showError('#status',error)}finally{refreshInFlight=false}
}
$('#refresh').onclick=()=>refresh(true);
$('#pollToggle').onclick=()=>{setPollingPaused(!pollingPaused);if(!pollingPaused)refresh()};
function updateSessionCountdown(){
  if(!sessionUntil){show('#sessionCountdown','No session timer started in this browser.');return}
  const remaining=Math.max(0,Math.ceil((sessionUntil-Date.now())/1000));
  if(!remaining){sessionUntil=0;show('#sessionCountdown','Estimated session lifetime elapsed; pair again if management requests are rejected.');return}
  show('#sessionCountdown','Estimated session time remaining: '+Math.floor(remaining/60)+'m '+String(remaining%60).padStart(2,'0')+'s');
}
setInterval(updateSessionCountdown,1000);
async function withoutPolling(action){
  const resume=!pollingPaused;
  if(resume)setPollingPaused(true);
  try{return await action()}finally{if(resume)setPollingPaused(false)}
}
function setPollingPaused(paused){
  pollingPaused=paused;
  $('#pollToggle').setAttribute('aria-pressed',String(!paused));
  $('#pollToggle').textContent=paused?'Resume telemetry polling':'Pause telemetry polling';
}
$('#reboot').onclick=async()=>{if(!confirm('Reboot the ESP32 now?'))return;try{await request('/api/reboot',{method:'POST',headers:{'Content-Type':'text/plain'},body:'REBOOT'});show('#status','Reboot accepted; reconnect after restart.')}catch(error){show('#status','Reboot failed: '+error.message)}};
$('#wifiStatus').onclick=async()=>{try{showJson('#wifiStatusOut',await request('/api/wifi/status'))}catch(error){showError('#wifiStatusOut',error)}};
$('#wifiScan').onclick=async()=>{try{showJson('#wifiScanOut',await withoutPolling(()=>request('/api/wifi/scan',{timeoutMs:25000})))}catch(error){showError('#wifiScanOut',error)}};
$('#wifiForm').onsubmit=async event=>{event.preventDefault();if(!confirm('Connect using these credentials? Confirm action: CONNECT'))return;const payload=JSON.stringify({ssid:$('#ssidInput').value,password:$('#passwordInput').value,mode:'apsta',timeout_ms:30000,confirm:'CONNECT'});if(new TextEncoder().encode(payload).length>256){show('#wifiConnectOut','Request exceeds the 256-byte API body limit.');return}try{showJson('#wifiConnectOut',await withoutPolling(()=>request('/api/wifi/connect',{method:'POST',headers:{'Content-Type':'application/json'},body:payload,timeoutMs:40000})));$('#passwordInput').value=''}catch(error){showError('#wifiConnectOut',error)}};
$('#wifiClear').onclick=async()=>{if(!confirm('Forget saved STA credentials?'))return;try{showJson('#wifiConnectOut',await request('/api/wifi/clear',{method:'POST',headers:{'Content-Type':'text/plain'},body:'CLEAR'}))}catch(error){showError('#wifiConnectOut',error)}};
$('#termForm').onsubmit=async event=>{event.preventDefault();const command=$('#termInput').value;if(!command)return;$('#termInput').value='';try{const result=await request('/api/term',{method:'POST',headers:{'Content-Type':'text/plain'},body:command});$('#termOut').textContent+='\n> '+command+'\n'+(result.output||JSON.stringify(result));$('#termOut').scrollTop=$('#termOut').scrollHeight}catch(error){$('#termOut').textContent+='\n'+error.message}};
$('#termHistory').onclick=async()=>{try{showJson('#termHistoryOut',await request('/api/term/history'))}catch(error){showError('#termHistoryOut',error)}};
$('#deviceRefresh').onclick=async()=>{try{showJson('#deviceOut',await request('/api/device'))}catch(error){showError('#deviceOut',error)}};
$('#btRefresh').onclick=async()=>{try{showJson('#btOut',await request('/api/bt/status'))}catch(error){showError('#btOut',error)}};
refresh();refreshSecurityStatus();setInterval(refresh,3000);
</script>
</body>
</html>"##;
