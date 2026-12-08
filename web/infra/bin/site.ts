import { App } from 'aws-cdk-lib';
import { SiteStack } from '../lib/site-stack';

const app = new App();

new SiteStack(app, 'LuciferSite', {
  env: { account: '477973240136', region: 'us-east-1' },
  description: 'luminifer.casaroja.es (and lucifer.casaroja.es, redirected): the luminifer send/receive site, a private S3 bucket behind CloudFront on the flat-rate Free plan',
  analyticsReporting: false,
  terminationProtection: true,
  // Cost-allocation tags, as on the account's other stacks. CDK copies stack
  // tags to every taggable resource in it.
  tags: { app: 'lucifer', project: 'phosphorous' },
});
