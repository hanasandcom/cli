// No local execution. The status fixture alone requests a signed read-only host check.
const tiny = process.argv.includes("--tiny")
const explanation = process.argv.includes("--explain")
const statusCase = process.argv.includes("--status")
import { homedir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
const config = process.platform === 'darwin' ? join(homedir(),'Library/Application Support') :
    process.env.XDG_CONFIG_HOME || join(homedir(),'.config')
const {id,token} = await Bun.file(join(config,'hanasand/session.json')).json()
if (!id || !token) throw Error('Sign in with hanasand login')
const conversationId = crypto.randomUUID()
const socket = new WebSocket('wss://api.hanasand.com/api/client/ws/gpt')
function stop(reason) {
    console.error(reason)
    process.exit(1)
}
socket.onopen = () => socket.send(JSON.stringify({type:'auth',id,token}))
socket.onerror = () => stop('Inference socket error')
socket.onclose = () => stop('Inference socket closed')
let ready, pending
const authenticated = new Promise(resolve => { ready = resolve })
socket.onmessage = ({data}) => {
    const e = JSON.parse(data)
    if (e.type === 'auth_error') stop('Sign in again with hanasand login')
    if (e.type === 'auth_ok') ready()
    if (!pending || e.conversationId !== conversationId || e.assistantMessageId !== pending.turn) return
    if (e.type === 'prompt_error') stop('Authenticated inference error: ' + String(e.error || 'unknown').slice(0,150))
    if ((tiny || explanation) && e.type === 'prompt_tool') pending.extra++
    if (statusCase && e.type === 'prompt_tool') {
        // The broker publishes validated targets on completion. Match the
        // dispatch and result by tool ID, never by progress label.
        const host = /^hanasand_host_tool_\d+_\d+$/.test(e.toolId)
        if (host && e.toolExecutionStarted === true && e.toolState === 'running') {
            if (pending.tool != null) pending.extra++
            else {
                pending.tool = Math.ceil(performance.now()-pending.start)
                pending.call = e.toolId
            }
        }
        if (host && e.toolState === 'completed' && e.toolTargets?.length &&
            (pending.call !== e.toolId || e.toolTargets.length !== 1)) pending.extra++
        if (host) console.error("HOST_EVENT",e.toolState,Boolean(e.toolExecutionStarted),e.toolTargets?.length ?? 0)
        if (host && pending.call === e.toolId && e.toolState === 'completed' &&
            e.toolTargets?.length === 1 && e.toolTargets[0].type === 'host' &&
            [e.toolTargets[0].id,e.toolTargets[0].name].some(x => String(x).toLowerCase()==='inspur')) pending.verified=true
        if (e.toolId === 'team-plan' || (e.toolExecutionStarted && !host)) pending.extra++
    }
    if (e.type === 'prompt_delta') {
        if (e.delta && pending.first == null) {
            pending.first = Math.round(performance.now()-pending.start)
            console.error('FIRST_DELTA',pending.first)
        }
        pending.text += e.delta || ''
    }
    if (e.type === 'prompt_complete') {
        const content = e.content || pending.text
        if (!content) stop('Empty completion')
        console.log(JSON.stringify(process.argv.includes("--timed")
            ? {content, ...(tiny || explanation ? {unnecessary_actions:pending.extra} : {}),
               decode_tps: Number.isFinite(e.metrics?.decodeTps) && e.metrics.decodeTps > 0 ? e.metrics.decodeTps : null,
               served_model: e.metrics?.servedModel ?? null,
               generated_tokens:e.generatedTokens ?? e.metrics?.generatedTokens ?? null, ...(statusCase ? {remote_tool_ms:pending.tool ?? null,verified_host:pending.verified===true,unnecessary_actions:pending.extra}:{}), first_delta_ms:pending.first ?? null, completion_ms:Math.round(performance.now()-pending.start)}
            : content))
        console.error('AUTH_COMPLETE',e.generatedTokens ?? e.metrics?.generatedTokens ?? '-',Math.round(performance.now()-pending.start))
        pending.resolve()
        pending = null
    }
}
await authenticated
if (process.argv.includes("--check")) process.exit(0)
for await (const line of createInterface({input:process.stdin})) {
    const messages = JSON.parse(line)
    if (!Array.isArray(messages) || !messages.every(m => ['system','assistant','user'].includes(m.role) && (typeof m.content === 'string' || (m.role === 'user' && Array.isArray(m.content) && m.content.every(part => part.type === 'text' && typeof part.text === 'string'))))) stop('Invalid messages')
    if (tiny && (messages.at(-1)?.role !== 'user' || messages.slice(0,-1).some(m=>m.role!=='system') ||
        !/^Convert to uppercase: [a-z ]{5,80}$/.test(messages.at(-1).content))) stop('Unexpected tiny fixture')
    if (explanation && (messages.at(-1)?.role !== 'user' || messages.slice(0,-1).some(m=>m.role!=='system') ||
        !['Explain why the sky looks blue in simple English.', 'Explain how DNS caching works for a beginner.',
          'Explain why ice floats on water in simple English.', 'Explain how a rainbow forms in simple English.',
          'Explain why the Moon has phases in simple English.'].includes(messages.at(-1).content))) stop('Unexpected explanation fixture')
    if (statusCase && (messages.at(-1)?.role !== 'user' || !["How is Inspur doing right now?", "hvordan går det med inspur", "can you check Inspur's current health?", "hvordan står det til med Inspur nå?", "Show the current status of Inspur", "and Inspur?", "og Inspur?", "Inspur too?", "hva med Inspur?", "same for Inspur?"].includes(messages.at(-1)?.content))) stop('Unexpected status fixture')
    const turn = crypto.randomUUID()
    await new Promise(resolve => {
        pending = {turn,resolve,extra:0,text:'',start:performance.now()}
        socket.send(JSON.stringify({type:'prompt_request',conversationId,assistantMessageId:turn,
            clientName:'hanasand-inspur',inferenceTier:'auto',explicitClient:false,scene3d:false,localActions:statusCase || explanation || tiny ? undefined : true,temperature:0.25,priority:'normal',
            messages:messages.map(({role,content})=>({role,content}))}))
    })
}
process.exit(0)
