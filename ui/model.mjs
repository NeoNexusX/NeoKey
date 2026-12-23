// The V75X can report 01 even when its charge is rising. Preserve both sources of evidence.
const minute = 60_000
const hour = 60 * minute
export const DEFAULT_DEVICE_ID = 'atk-v75x'
export const pointTransport = p => p?.transport || (p?.wireless ? '2.4G' : 'USB')
export const filterPointsByDevice = (points, deviceId = DEFAULT_DEVICE_ID) =>
  points.filter(p => (p.device || DEFAULT_DEVICE_ID) === deviceId)

export const isGap = (a, b) => !a || !b || b.t <= a.t ||
  b.t-a.t > (a.wireless ? 16 : 8)*minute || b.firmware!==a.firmware ||
  a.wireless!==b.wireless || pointTransport(a)!==pointTransport(b)

export function chargeSessions(points) {
  const sessions=[]
  let prev, current, lastRise=0
  for(const p of points) {
    if(isGap(prev,p)) { current=null; prev=null }
    const reported=p.code===2
    const rising=prev && p.level>prev.level && !p.wireless
    if(!reported && (!prev || p.level<prev.level || p.t-lastRise>20*minute)) current=null
    if(reported || rising) {
      if(!current) {
        current={start:rising?prev:p,end:p,reported:false}
        sessions.push(current)
      }
      current.reported ||= reported
      lastRise=p.t
    }
    if(current) current.end=p
    prev=p
  }
  return sessions.reverse()
}

export function estimate(points) {
  const latest=points.at(-1)
  let first=latest
  if(!latest || !latest.wireless || latest.code===2) return null
  for(let i=points.length-2;i>=0;i--){
    const p=points[i]
    if(isGap(p,first)||p.code===2||p.level<first.level) break
    first=p
  }
  const hours=(latest.t-first.t)/hour, drop=first.level-latest.level
  return {hours,drop,remaining:hours>=1 && drop>=10 ? hours*latest.level/drop : null}
}

// Aggregate observed decreases on sufficiently long, uninterrupted discharge segments.
// This is a history of device readings, not the lifetime cycle count of the cell.
export function observedDrop(points) {
  let decline=0
  for(let i=1;i<points.length;i++){
    const p=points[i], a=points[i-1]
    if(p.wireless && !isGap(a,p) && p.code!==2 && a.code!==2)
      decline+=Math.max(0,a.level-p.level)
  }
  return decline
}

export function status(device, points) {
  if(!device) return '未连接'
  if(device.level == null) return '设备未上报电量'
  if(device.code===2) return '正在充电'
  const low=device.level<=20?'电量偏低 · ':''
  if(device.wireless) return low+'正在使用电池'
  if(device.level===100) return '电量已满'
  if(chargeSessions(points)[0]?.end===points.at(-1) && points.length) return '电量上升 · 推测正在充电'
  return low+'USB 供电'
}

// Color of the level meter: green while charging, red when nearly empty.
export const tone=device=>device?.code===2?'charging':device&&device.level!=null&&device.level<=20?'low':device&&device.level==null?'none':'normal'
export const sleepLabel=seconds=>seconds===65535?'从不':seconds%60?seconds+' 秒':seconds/60+' 分钟'
export const durationLabel=minutes=>minutes>0?minutes+' 分钟':'不足 1 分钟'

export const effects=['','随波逐流','彩云纷飞','峰回路转','光之审判','呼吸','常亮','踏雪无痕','泛起涟漪','奔逸绝尘','暗流涌动','百花争艳','流星赶月','大鹏展翅','川流不息','落雨纷纷','左右逢源','众志成城','速度激情','','关闭背光']
export const hasSpeed=n=>n!==6 && n<16
export const hasColor=n=>![4,11,12,17,18,20].includes(n)

// Median full-charge equivalents reduce the influence of one atypical session.
// Never turn these values into battery health or a replacement date.
export function runtimeTrend(points) {
  const samples=[]
  let a=null,b=null
  function finish(){
    if(!a||!b) return
    const hours=(b.t-a.t)/hour, drop=a.level-b.level
    if(hours>=1 && drop>=10) samples.push(hours*100/drop)
  }
  for(const p of points){
    if(!p.wireless || p.code===2){finish(); a=b=null;continue}
    if(isGap(b,p)||p.level>b.level){finish();a=p}
    b=p
  }
  finish()
  const median=data=>{
    const v=data.sort((a,b)=>a-b), m=Math.floor(v.length/2)
    return v.length%2?v[m]:(v[m-1]+v[m])/2
  }
  const full=samples.length?median(samples.slice(-3)):null
  return {segments:samples.length,full,change:samples.length>=6?(full/median(samples.slice(0,3))-1)*100:null}
}
