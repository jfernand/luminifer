import { CfnOutput, CfnResource, Duration, RemovalPolicy, Stack, StackProps } from 'aws-cdk-lib';
import * as acm from 'aws-cdk-lib/aws-certificatemanager';
import * as cloudfront from 'aws-cdk-lib/aws-cloudfront';
import * as origins from 'aws-cdk-lib/aws-cloudfront-origins';
import * as route53 from 'aws-cdk-lib/aws-route53';
import * as targets from 'aws-cdk-lib/aws-route53-targets';
import * as s3 from 'aws-cdk-lib/aws-s3';
import * as wafv2 from 'aws-cdk-lib/aws-wafv2';
import { Construct } from 'constructs';

const DOMAIN = 'luminifer.casaroja.es';
// The site's name before the crate was renamed. It still answers, with a
// permanent redirect to DOMAIN, so links already published keep working.
const OLD_DOMAIN = 'lucifer.casaroja.es';
// The existing casaroja.es zone. It is not attached to the pricing plan: that
// would cap it at the Free plan's 50 records and tie the other sites' DNS to
// this distribution's plan.
const ZONE = { hostedZoneId: 'Z0754445AFRVQ5WHZNCR', zoneName: 'casaroja.es' };
// Requests one IP may make in 5 minutes before WAF blocks it. A visit loads
// fewer than 10 files.
const RATE_LIMIT = 300;

/**
 * The luminifer site: a private S3 bucket served only through CloudFront (OAC),
 * on CloudFront's flat-rate Free plan.
 *
 * The plan costs nothing and never bills overage. Past its allowance (1M
 * requests, 100 GB a month) delivery may be slowed instead. It requires a WAF
 * web ACL on the distribution, which here holds one rate-based rule, and it
 * allows only managed cache and response-header policies; the pages carry
 * their Content Security Policy in a <meta> tag instead.
 */
export class SiteStack extends Stack {
  constructor(scope: Construct, id: string, props?: StackProps) {
    super(scope, id, props);

    const zone = route53.HostedZone.fromHostedZoneAttributes(this, 'Zone', ZONE);

    const bucket = new s3.Bucket(this, 'SiteBucket', {
      // Named for the old domain; renaming a bucket means replacing it.
      bucketName: OLD_DOMAIN,
      blockPublicAccess: s3.BlockPublicAccess.BLOCK_ALL,
      encryption: s3.BucketEncryption.S3_MANAGED,
      objectOwnership: s3.ObjectOwnership.BUCKET_OWNER_ENFORCED,
      enforceSSL: true,
      removalPolicy: RemovalPolicy.RETAIN,
    });

    const certificate = new acm.Certificate(this, 'Certificate', {
      domainName: DOMAIN,
      subjectAlternativeNames: [OLD_DOMAIN],
      validation: acm.CertificateValidation.fromDns(zone),
    });

    const webAcl = new wafv2.CfnWebACL(this, 'WebAcl', {
      name: 'lucifer-site',
      description: `${DOMAIN}: per-IP rate limit`,
      scope: 'CLOUDFRONT',
      defaultAction: { allow: {} },
      visibilityConfig: {
        cloudWatchMetricsEnabled: true,
        metricName: 'lucifer-site',
        sampledRequestsEnabled: true,
      },
      rules: [
        {
          name: 'rate-limit-per-ip',
          priority: 0,
          action: { block: {} },
          statement: {
            rateBasedStatement: {
              limit: RATE_LIMIT,
              aggregateKeyType: 'IP',
              evaluationWindowSec: 300,
            },
          },
          visibilityConfig: {
            cloudWatchMetricsEnabled: true,
            metricName: 'lucifer-site-rate-limit',
            sampledRequestsEnabled: true,
          },
        },
      ],
    });

    // Requests for the old name get a 301 to the same path on the new one.
    const redirectOld = new cloudfront.Function(this, 'RedirectOldDomain', {
      runtime: cloudfront.FunctionRuntime.JS_2_0,
      comment: `${OLD_DOMAIN} -> ${DOMAIN}`,
      code: cloudfront.FunctionCode.fromInline(`
function handler(event) {
  var request = event.request;
  var host = request.headers.host ? request.headers.host.value : '';
  if (host !== '${OLD_DOMAIN}') return request;
  var query = Object.keys(request.querystring).map(function (k) {
    var v = request.querystring[k];
    return v.value === '' ? k : k + '=' + v.value;
  }).join('&');
  return {
    statusCode: 301,
    statusDescription: 'Moved Permanently',
    headers: { location: { value: 'https://${DOMAIN}' + request.uri + (query ? '?' + query : '') } },
  };
}`),
    });

    const distribution = new cloudfront.Distribution(this, 'Distribution', {
      comment: DOMAIN,
      domainNames: [DOMAIN, OLD_DOMAIN],
      certificate,
      minimumProtocolVersion: cloudfront.SecurityPolicyProtocol.TLS_V1_2_2021,
      httpVersion: cloudfront.HttpVersion.HTTP2_AND_3,
      defaultRootObject: 'index.html',
      webAclId: webAcl.attrArn,
      defaultBehavior: {
        origin: origins.S3BucketOrigin.withOriginAccessControl(bucket),
        viewerProtocolPolicy: cloudfront.ViewerProtocolPolicy.REDIRECT_TO_HTTPS,
        allowedMethods: cloudfront.AllowedMethods.ALLOW_GET_HEAD,
        compress: true,
        // Managed policies only: the Free plan doesn't allow custom ones.
        cachePolicy: cloudfront.CachePolicy.CACHING_OPTIMIZED,
        responseHeadersPolicy: cloudfront.ResponseHeadersPolicy.SECURITY_HEADERS,
        functionAssociations: [
          { function: redirectOld, eventType: cloudfront.FunctionEventType.VIEWER_REQUEST },
        ],
      },
      // CloudFront may read objects but not list the bucket, so a missing file
      // comes back as 403. Both go to the 404 page.
      errorResponses: [403, 404].map((httpStatus) => ({
        httpStatus,
        responseHttpStatus: 404,
        responsePagePath: '/404.html',
        ttl: Duration.minutes(1),
      })),
    });

    // The flat-rate Free plan. Free subscriptions are active at once, with no
    // approval step. CloudFormation creates this last and deletes it first.
    new CfnResource(this, 'FreePlan', {
      type: 'AWS::PricingPlanManager::Subscription',
      properties: {
        PlanFamily: 'CloudFront',
        PlanTier: 'FREE',
        UsageLevel: 'DEFAULT',
        ResourceArns: [
          `arn:${this.partition}:cloudfront::${this.account}:distribution/${distribution.distributionId}`,
          webAcl.attrArn,
        ],
      },
    });

    const target = route53.RecordTarget.fromAlias(new targets.CloudFrontTarget(distribution));
    // The old name's records keep their IDs, so this deploy leaves them in place.
    new route53.ARecord(this, 'AliasA', { zone, recordName: OLD_DOMAIN, target });
    new route53.AaaaRecord(this, 'AliasAAAA', { zone, recordName: OLD_DOMAIN, target });
    new route53.ARecord(this, 'LuminiferA', { zone, recordName: DOMAIN, target });
    new route53.AaaaRecord(this, 'LuminiferAAAA', { zone, recordName: DOMAIN, target });

    new CfnOutput(this, 'BucketName', { value: bucket.bucketName });
    new CfnOutput(this, 'DistributionId', { value: distribution.distributionId });
    new CfnOutput(this, 'Url', { value: `https://${DOMAIN}/` });
  }
}
