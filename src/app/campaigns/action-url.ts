import { withQuery } from 'ufo'

import type { Campaign, CampaignContent } from '@open-pencil/feedback/contract'

/**
 * Where the campaign's action leads, named by the campaign in `from`, so the site's visit counts
 * show which campaign brought someone even from installs that share no usage stats.
 */
export function campaignActionURL(campaign: Campaign, content: CampaignContent): string | null {
  return content.action ? withQuery(content.action.url, { from: campaign.id }) : null
}
